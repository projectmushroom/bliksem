//! Output-only Core Audio taps. Opening an input stream on a duplex device
//! would capture its microphone. We only use CPAL for output discovery.
use cpal::traits::{DeviceTrait, HostTrait};
use objc2::{AnyThread, runtime::AnyObject};
use objc2_core_audio::*;
use objc2_core_audio_types::*;
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{ffi::c_void, ptr::NonNull, sync::mpsc, time::Duration};

struct Feed {
    samples: Consumer<f32>,
    rate: u32,
}

// The producer has a stable address from registration through IOProc teardown.
struct Tap {
    tap: AudioObjectID,
    aggregate: AudioObjectID,
    callback: AudioDeviceIOProcID,
    writer: Box<Producer<f32>>,
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: these IDs belong to this tap, including on partial setup.
        unsafe {
            if self.callback.is_some() {
                AudioDeviceStop(self.aggregate, self.callback);
                AudioDeviceDestroyIOProcID(self.aggregate, self.callback);
            }
            if self.aggregate != 0 {
                AudioHardwareDestroyAggregateDevice(self.aggregate);
            }
            if self.tap != 0 {
                AudioHardwareDestroyProcessTap(self.tap);
            }
        }
    }
}

unsafe extern "C-unwind" fn receive(
    _: AudioObjectID,
    _: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    _: NonNull<AudioTimeStamp>,
    _: NonNull<AudioBufferList>,
    _: NonNull<AudioTimeStamp>,
    context: *mut c_void,
) -> i32 {
    // SAFETY: Core Audio serializes this IOProc and supplies a variable-length
    // list for this cycle. The private aggregate contains just the float tap.
    let writer = unsafe { &mut *context.cast::<Producer<f32>>() };
    let buffers = unsafe {
        let p = input.as_ptr();
        std::slice::from_raw_parts(
            std::ptr::addr_of!((*p).mBuffers).cast::<AudioBuffer>(),
            (*p).mNumberBuffers as usize,
        )
    };
    // Interleaved or planar, including mono. Average the first stereo pair.
    let data = |b: &AudioBuffer| {
        if b.mData.is_null() {
            return &[][..];
        }
        // SAFETY: Core Audio owns these aligned float samples until we return.
        unsafe { std::slice::from_raw_parts(b.mData.cast::<f32>(), b.mDataByteSize as usize / 4) }
    };
    let Some(first) = buffers.first() else {
        return 0;
    };
    let channels = first.mNumberChannels.max(1) as usize;
    let second = buffers.get(1).map(data).unwrap_or_default();
    for sample in crate::visual::mono(data(first), channels, second) {
        if writer.push(sample).is_err() {
            break;
        }
    }
    0
}

fn check(status: i32) -> Result<(), i32> {
    if status == 0 { Ok(()) } else { Err(status) }
}

impl Tap {
    fn open(uid: &str) -> Result<(Self, Feed), i32> {
        let (writer, samples) = RingBuffer::new(16384);
        let mut t = Self {
            tap: 0,
            aggregate: 0,
            callback: None,
            writer: Box::new(writer),
        };
        // SAFETY: all ObjC objects live through their use. Stream zero is the
        // first output stream of the selected hardware UID. Exclude no apps.
        unsafe {
            let desc = CATapDescription::initExcludingProcesses_andDeviceUID_withStream(
                CATapDescription::alloc(),
                &NSArray::new(),
                &NSString::from_str(uid),
                0,
            );
            let name = NSString::from_str("BLIKSEM Visualizer");
            desc.setName(&name);
            desc.setPrivate(true);
            desc.setMuteBehavior(CATapMuteBehavior::Unmuted);
            check(AudioHardwareCreateProcessTap(Some(&desc), &mut t.tap))?;
            let address = AudioObjectPropertyAddress {
                mSelector: kAudioTapPropertyFormat,
                mScope: kAudioObjectPropertyScopeGlobal,
                mElement: kAudioObjectPropertyElementMain,
            };
            let mut format: AudioStreamBasicDescription = std::mem::zeroed();
            let mut size = size_of::<AudioStreamBasicDescription>() as u32;
            check(AudioObjectGetPropertyData(
                t.tap,
                NonNull::from(&address),
                0,
                std::ptr::null(),
                NonNull::from(&mut size),
                NonNull::from(&mut format).cast(),
            ))?;
            if format.mFormatID != kAudioFormatLinearPCM
                || format.mFormatFlags & kAudioFormatFlagIsFloat == 0
                || format.mBitsPerChannel != 32
                || !(8000.0..=384000.0).contains(&format.mSampleRate)
            {
                return Err(-50);
            }

            let tap_uid = desc.UUID().UUIDString();
            let unique = NSString::from_str(&format!("za.bliksem.tap.{tap_uid}"));
            let yes = NSNumber::new_bool(true);
            let sub = NSDictionary::<NSString, AnyObject>::from_slices(
                &[&*NSString::from_str("uid"), &*NSString::from_str("drift")],
                &[&tap_uid, &yes],
            );
            let taps = NSArray::from_slice(&[&*sub]);
            let keys = ["uid", "name", "private", "taps", "tapautostart"].map(NSString::from_str);
            let dict = NSDictionary::<NSString, AnyObject>::from_slices(
                &keys.each_ref().map(|k| &**k),
                &[&unique, &name, &yes, &taps, &yes],
            );
            let props: &CFDictionary<NSString, AnyObject> = (*dict).as_ref();
            check(AudioHardwareCreateAggregateDevice(
                props.as_opaque(),
                NonNull::from(&mut t.aggregate),
            ))?;
            check(AudioDeviceCreateIOProcID(
                t.aggregate,
                Some(receive),
                std::ptr::from_mut(&mut *t.writer).cast(),
                NonNull::from(&mut t.callback),
            ))?;
            check(AudioDeviceStart(t.aggregate, t.callback))?;
            Ok((
                t,
                Feed {
                    samples,
                    rate: format.mSampleRate.round() as u32,
                },
            ))
        }
    }
}

#[derive(Clone, PartialEq)]
struct Output {
    uid: String,
    name: String,
    rate: u32,
}

fn output(device: cpal::Device) -> Option<Output> {
    Some(Output {
        uid: device.id().ok()?.id().to_owned(),
        name: device.description().ok()?.name().to_owned(),
        rate: device.default_output_config().ok()?.sample_rate(),
    })
}

type Update = (String, Option<Feed>);

// Device changes and the first-use permission prompt stay off the render
// thread. Dropping the command sender wakes the worker and releases the tap.
fn monitor(commands: mpsc::Receiver<()>, updates: mpsc::Sender<Update>) {
    if !objc2::available!(macos = 14.2) {
        let _ = updates.send(("NEEDS MACOS 14-2".into(), None));
        return;
    }
    let host = cpal::default_host();
    let mut pin: Option<Output> = None;
    let mut active = None;
    let mut tap = None;
    let mut cycle = false;
    loop {
        let selected = objc2::rc::autoreleasepool(|_| {
            if cycle || pin.is_some() {
                let mut all: Vec<_> = host
                    .output_devices()
                    .into_iter()
                    .flatten()
                    .filter_map(output)
                    .collect();
                all.sort_by(|a, b| a.uid.cmp(&b.uid));
                if cycle {
                    pin = match &pin {
                        None => all.first().cloned(),
                        Some(p) => all
                            .iter()
                            .position(|d| d.uid == p.uid)
                            .and_then(|i| all.get(i + 1))
                            .cloned(),
                    };
                }
                if let Some(p) = &pin {
                    return all.into_iter().find(|d| d.uid == p.uid);
                }
            }
            host.default_output_device().and_then(output)
        });
        if cycle || active.as_ref() != Some(&selected) {
            tap.take();
            let mut label = match &pin {
                Some(p) => format!("PIN / {}", p.name),
                None => format!(
                    "AUTO / {}",
                    selected.as_ref().map_or("DEFAULT", |d| &d.name)
                ),
            };
            let feed = selected.as_ref().and_then(|d| {
                match objc2::rc::autoreleasepool(|_| Tap::open(&d.uid)) {
                    Ok((t, f)) => {
                        tap = Some(t);
                        Some(f)
                    }
                    Err(status) => {
                        eprintln!("BLIKSEM: Core Audio tap failed ({status})");
                        label = "CHECK AUDIO ACCESS / O OUTPUT".into();
                        None
                    }
                }
            });
            if updates.send((label, feed)).is_err() {
                break;
            }
            active = Some(selected);
        }
        cycle = match commands.recv_timeout(Duration::from_secs(1)) {
            Ok(()) => true,
            Err(mpsc::RecvTimeoutError::Timeout) => false,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
    }
}

#[derive(Default)]
pub struct Capture {
    worker: Option<(mpsc::Sender<()>, mpsc::Receiver<Update>)>,
    label: String,
    feed: Option<Feed>,
}
impl Capture {
    pub fn output_label(&self) -> String {
        self.label.clone()
    }
    pub fn next_output(&mut self) {
        if let Some((tx, _)) = &self.worker {
            let _ = tx.send(());
        }
    }
    pub fn pump(&mut self, show: &mut subphase::Show) -> bool {
        let (_, rx) = self.worker.get_or_insert_with(|| {
            let (tx, commands) = mpsc::channel();
            let (updates, rx) = mpsc::channel();
            std::thread::spawn(move || monitor(commands, updates));
            (tx, rx)
        });
        while let Ok((label, feed)) = rx.try_recv() {
            self.label = label;
            self.feed = feed;
            show.reset_audio();
        }
        let Some(feed) = &mut self.feed else {
            return false;
        };
        let n = feed.samples.slots();
        show.feed(feed.rate, (0..n).filter_map(|_| feed.samples.pop().ok()));
        true
    }
}
