//! Optional Linux output monitor. Only Capture::pump starts any processes.
use crate::Show;
use std::{
    io::{self, BufRead, BufReader, Read},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

struct Pipe<T> {
    child: Child,
    rx: Receiver<T>,
}
impl<T> Drop for Pipe<T> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn pipe<T: Send + 'static>(
    name: &str,
    args: &[&str],
    read: impl FnOnce(std::process::ChildStdout, mpsc::SyncSender<T>) + Send + 'static,
) -> io::Result<Pipe<T>> {
    let mut child = Command::new(name)
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(12);
    thread::spawn(move || read(stdout, tx));
    Ok(Pipe { child, rx })
}

#[derive(Clone, Debug, PartialEq)]
struct Output {
    name: String,
    label: String,
    monitor: String,
}

#[derive(Default)]
struct Outputs {
    default: String,
    all: Vec<Output>,
}

fn pactl(args: &[&str]) -> io::Result<String> {
    let out = Command::new("pactl")
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other("cannot query playback devices"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

impl Outputs {
    // Enumerate *sinks*, never sources. Only their explicit Monitor Source
    // may be passed to parec. An unplugged selection stays pinned.
    fn parse(default: String, sinks: &str) -> Self {
        let mut all = Vec::new();
        let (mut name, mut label) = ("", "");
        for line in sinks.lines().map(str::trim) {
            if line.starts_with("Sink #") {
                (name, label) = ("", "");
            } else if let Some(n) = line.strip_prefix("Name: ") {
                name = n;
            } else if let Some(d) = line.strip_prefix("Description: ") {
                label = d;
            } else if let Some(monitor) = line.strip_prefix("Monitor Source: ")
                && !name.is_empty()
                && monitor.ends_with(".monitor")
            {
                all.push(Output {
                    name: name.into(),
                    label: if label.is_empty() { name } else { label }.into(),
                    monitor: monitor.into(),
                });
            }
        }
        Self { default, all }
    }

    fn selected(&self, pin: Option<&Output>) -> Option<&Output> {
        let name = pin.map_or(&self.default, |o| &o.name);
        self.all.iter().find(|o| &o.name == name)
    }

    fn next(&self, pin: Option<&Output>) -> Option<Output> {
        let index = match pin {
            None => 0,
            Some(p) => self.all.iter().position(|o| o.name == p.name)? + 1,
        };
        self.all.get(index).cloned()
    }
}

// The subscribe reader also handles inventory changes, keeping potentially
// slow server queries off the UI and radio threads.
fn watch() -> io::Result<Pipe<Outputs>> {
    pipe("pactl", &["subscribe"], |stdout, tx| {
        let mut lines = BufReader::new(stdout).lines().map_while(Result::ok);
        while let Ok(list) = pactl(&["list", "sinks"]) {
            let default = pactl(&["get-default-sink"]).unwrap_or_default();
            if tx.send(Outputs::parse(default, &list)).is_err() {
                break;
            }
            if !lines.any(|l| {
                l.contains("on server") || (l.contains("on sink #") && !l.contains("'change'"))
            }) {
                break;
            }
        }
    })
}

struct Input {
    monitor: String,
    audio: Pipe<[u8; 480]>,
}
impl Input {
    fn open(monitor: &str) -> io::Result<Self> {
        let audio = pipe(
            "parec",
            &[
                &format!("--device={monitor}"),
                "--raw",
                "--rate=24000",
                "--format=s16ne",
                "--channels=1",
                "--latency-msec=20",
                "--process-time-msec=10",
                "--client-name=Subphase",
            ],
            |mut stdout, tx| {
                let mut block = [0; 480];
                while stdout.read_exact(&mut block).is_ok() {
                    if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(block) {
                        break;
                    }
                }
            },
        )?;
        Ok(Self {
            monitor: monitor.into(),
            audio,
        })
    }
    fn pump(&self, show: &mut Show) -> io::Result<()> {
        for _ in 0..12 {
            match self.audio.rx.try_recv() {
                Ok(buf) => show.feed(
                    24000,
                    buf.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| i16::from_ne_bytes(*b) as f32 / 32768.),
                ),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return Err(io::Error::other("output monitor disconnected"));
                }
            }
        }
        Ok(())
    }
}

pub struct Capture {
    watch: Option<Pipe<Outputs>>,
    outputs: Outputs,
    pin: Option<Output>,
    input: Option<Input>,
    retry: Instant,
}
impl Default for Capture {
    fn default() -> Self {
        Self {
            watch: None,
            outputs: Outputs::default(),
            pin: None,
            input: None,
            retry: Instant::now(),
        }
    }
}
impl Capture {
    pub fn next_output(&mut self) {
        self.pin = self.outputs.next(self.pin.as_ref());
        self.retry = Instant::now();
    }

    pub fn output_label(&self) -> String {
        match &self.pin {
            Some(p) => format!("PIN / {}", p.label),
            None => format!(
                "AUTO / {}",
                self.outputs.selected(None).map_or("DEFAULT", |p| &p.label)
            ),
        }
    }

    fn update(&mut self, show: &mut Show) -> io::Result<bool> {
        if self.watch.is_none() {
            self.watch = Some(watch()?);
        }
        let events = &self.watch.as_ref().unwrap().rx;
        loop {
            match events.try_recv() {
                Ok(outputs) => self.outputs = outputs,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return Err(io::Error::other("audio service disconnected"));
                }
            }
        }
        let selected = self.outputs.selected(self.pin.as_ref());
        if self.input.as_ref().map(|i| &i.monitor) != selected.map(|s| &s.monitor) {
            self.input = None;
            show.reset_audio();
            if let Some(output) = selected {
                self.input = Some(Input::open(&output.monitor)?);
            }
        }
        if let Some(input) = &self.input {
            input.pump(show)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn pump(&mut self, show: &mut Show) -> bool {
        if Instant::now() < self.retry {
            return false;
        }
        match self.update(show) {
            Ok(ready) => ready,
            Err(e) => {
                eprintln!("Subphase: {e}");
                self.input = None;
                self.watch = None;
                self.outputs = Outputs::default();
                show.reset_audio();
                self.retry = Instant::now() + Duration::from_secs(2);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follow_default_pin_cycle_and_unplug() {
        let mut outputs = Outputs::parse(
            "desk".into(),
            "Sink #1\n Name: desk\n Description: Speakers\n Monitor Source: desk.monitor\n\
             Sink #2\n Name: bt\n Description: Headset\n Monitor Source: bt.monitor\n\
             Sink #3\n Name: bad\n Monitor Source: mic",
        );
        assert_eq!(outputs.all.len(), 2);
        let first = outputs.next(None).unwrap();
        assert_eq!(outputs.selected(None), Some(&first));
        outputs.default = "bt".into();
        assert_eq!(outputs.selected(None).unwrap().label, "Headset");
        assert_eq!(
            outputs.selected(Some(&first)).unwrap().monitor,
            "desk.monitor"
        );
        let last = outputs.next(Some(&first)).unwrap();
        assert!(outputs.next(Some(&last)).is_none());
        outputs.all.remove(0);
        assert!(outputs.selected(Some(&first)).is_none());
        assert!(outputs.next(Some(&first)).is_none());
    }
}
