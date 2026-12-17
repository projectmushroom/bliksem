struct Params {
    size: vec4f,
    clock: vec4f,
    audio: vec4f,
    mixData: vec4f,
    display: vec4f,
    look: vec4f, // colour amount, seconds since drop, Bleed enabled, potato
    groove: vec4f, // laser aim, gated highs, beat phase, opening
    rig: vec4f, // span, twist, density, speed
    rows: array<vec4f, 32>, // bass, body, air, kick at 80 ms intervals, newest first
    wipe: f32, // fraction of a beat left in the changeover
}
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var memoryTex: texture_2d<f32>;
@group(0) @binding(2) var filtering: sampler;
@group(0) @binding(3) var auxiliary: texture_2d<f32>; // scene pass: fluid, present pass: HUD

@vertex
fn fullscreen(@builtin(vertex_index) i:u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p*2.-1.,0.,1.);
}

// Same phosphor and barrel coefficient as BLIKSEM's CRT. Colour is applied
// after feedback, so even a hot switch back to Phosphor has no RGB residue.
override CURVE: f32;
const amber = vec3f(1., 168./255., 31./255.);
fn sampleScene(uv:vec2f) -> vec3f {
    return textureSampleLevel(memoryTex, filtering, uv, 0.).rgb;
}

fn brightness(c:vec3f) -> f32 {
    // Preserve saturated blue and red lines on the single-colour tube.
    return dot(c,vec3f(.20,.24,.12)) + .44*max(c.r,max(c.g,c.b));
}

fn tube(uv:vec2f, y:f32, amount:f32) -> vec3f {
    let p = uv*2.-1.;
    let radius = length(p);
    let curvature = 1.-smoothstep(.38,1.,amount);
    let glass = p*(1.+CURVE*curvature*dot(p,p));
    let border = 1.-smoothstep(.995,1.,max(abs(glass.x),abs(glass.y)));
    let q = glass*.5+.5;
    let light = sampleScene(q);
    let value = brightness(light);
    if params.look.w > .5 {
        // One bilinear read per output pixel. Keep the amber glass and
        // scanlines at display resolution, with no extra taps for bloom.
        let mono = amber*min(1.,(.013+1.8*value)*(.86+.14*cos(y*2.094))*(1.-.22*dot(glass,glass)));
        return mix(mono,light,smoothstep(.13,.77,amount))*border;
    }
    let texel = 1.7 / params.size.xy;
    let dx = vec2f(texel.x,0.);
    let dy = vec2f(0.,texel.y);
    let halo = brightness(sampleScene(q-dx)+sampleScene(q+dx)+sampleScene(q-dy)+sampleScene(q+dy))*.25;
    let scanPitch = max(3.,round(params.display.y/330.));
    let lines = .83+.17*cos(6.2831853*y/scanPitch);
    let vignette = max(0.,1.-.22*pow(dot(glass,glass),2.));
    let glow = (.013 + 1.25*value + .54*halo)*lines*vignette;
    let mono = amber * min(1.,glow);
    if amount <= .001 { return mono*border; }

    // Bright filaments conduct colour first. The uneven front advances
    // across the glass with the music and retreats during the breakdown.
    let time = params.clock.x;
    let flow = noise(glass*3.6+vec2f(time*.31,-time*.24));
    let threshold = .14 + .29*radius + .18*flow + .15*(1.-sqrt(value));
    let opening = smoothstep(threshold-.068,threshold+.085,amount);
    let split = 4.*opening*(1.-opening);
    let shift = (1.5+params.audio.w*3.)*split*texel;
    let fringe = vec3f(sampleScene(q+shift).r,light.g,sampleScene(q-shift).b);
    let rgb = fringe*(1.+.24*split);
    return mix(mono,rgb,opening)*border;
}

@fragment
fn present(@builtin(position) pos:vec4f) -> @location(0) vec4f {
    let uv=pos.xy/params.display.xy;
    let age=params.look.y;
    var amount=params.look.x;
    var coord=uv;
    if params.look.z>0. && age<.48 {
        // A returning kick pushes a single wave of colour out of the tube.
        let ray=uv-.5;
        let radius=length(ray*params.display.xy)/length(params.display.xy);
        let front=age*1.8-radius;
        amount*=.46+.54*smoothstep(-.12,.04,front);
        coord-=ray*.052*exp(-220.*front*front);
    }
    var color:vec3f;
    if amount >= .999 {
        color=sampleScene(coord);
    } else {
        color=tube(coord,pos.y,amount);
    }
    if params.display.w>0. {
        let panelSize=vec2f(textureDimensions(auxiliary));
        let scale=clamp(params.display.x/(panelSize.x+100.),0.55,3.);
        let xy=vec2f(pos.x-params.display.x*0.5,pos.y-params.display.y)/scale;
        let panel=textureSampleLevel(auxiliary,filtering,xy/panelSize+vec2f(.5,1.),0.);
        let ink=mix(amber*panel.g,panel.rgb,smoothstep(.36,.95,params.look.x));
        color=mix(color,ink,panel.a);
    }
    if(params.display.z>0.) {
        color=select(color/12.92,pow((color+0.055)/1.055,vec3f(2.4)),color>vec3f(0.04045));
    }
    return vec4f(color,1.);
}

const tau=6.2831853;
var<private> t:f32;
var<private> m:f32;
var<private> seed:f32;
var<private> kick:f32;
var<private> bass:f32;
var<private> body:f32;
var<private> air:f32;
var<private> drop:f32;
var<private> drive:f32;
var<private> aim:f32;
var<private> hats:f32;
var<private> pulse:f32;
var<private> opening:f32;
var<private> lite:bool;
var<private> A:vec3f;
var<private> B:vec3f;
var<private> C:vec3f;
fn remainder(x:f32,n:f32)->f32 {return x-n*floor(x/n);}
fn turn(a: f32) -> mat2x2f { var c=cos(a); let s=sin(a); return mat2x2f(c,-s,s,c); }

fn hash(p: vec2f) -> f32 {
    var q = fract(p.xyx*vec3f(.1031,.1030,.0973));
    q += vec3f(dot(q,q.yzx+33.33));
    return fract((q.x+q.y)*q.z);
}
fn noise(p: vec2f) -> f32 {
    var i=floor(p); var f=fract(p);
    f=f*f*(3.-2.*f);
    return mix(mix(hash(i),hash(i+vec2f(1.,0.)),f.x),
               mix(hash(i+vec2f(0.,1.)),hash(i+1.),f.x),f.y);
}
fn mist(inputPos: vec2f) -> f32 {
    var p=inputPos;
    var r=0.; var a=.53;
    for(var i=0;i<select(5,2,lite);i++) {
        r+=a*noise(p);
        p=mat2x2f(1.6,1.21,-1.21,1.6)*p+5.;
        a*=.51;
    }
    return r;
}
fn glow(distance: f32, w: f32) -> f32 {
    let d=abs(distance)/w;
    return 1./(1.+d*d);
}
fn line(d: f32, w: f32) -> f32 {
    return 1.9*glow(d,w)+.29*glow(d,w*4.)+.065*glow(d,w*22.);
}
fn fold(x: f32, n: f32) -> f32 { return abs(fract(x*n/tau+.5)-.5)*tau/n; }

fn pigments() {
    let palette=i32(params.size.w);
    A=vec3f(.035,.91,1.); B=vec3f(.37,.035,1.); C=vec3f(1.,.042,.21);
    if (palette==1) { A=vec3f(1.,.15,.018); B=vec3f(.86,.012,.013); C=vec3f(1.,.69,.2); }
    if (palette==2) { A=vec3f(.58,1.,.07); B=vec3f(.01,.48,.23); C=vec3f(.64,1.,.91); }
    if (palette==3) { A=vec3f(1.,.09,.51); B=vec3f(.21,.032,1.); C=vec3f(.05,.74,1.); }
    if (palette==4) { A=vec3f(.82,.93,1.); B=vec3f(.21,.32,.45); C=vec3f(1.,.93,.84); }
}

// A sheet of discrete beams and the illuminated air between them.
fn fan(p: vec2f, pivot: f32, spread: f32, n: f32, hue: vec3f, offset: f32) -> vec3f {
    let d=length(p); let angle=atan2(p.y,p.x)-pivot;
    let u=angle/spread;
    let sector=u*n;
    let beamId=floor(sector+.5);
    let sweep=.5+.5*cos(beamId*1.2+offset+m*1.8);
    let dist=(sector-beamId)*spread/n*d;
    let strength=(.18+.82*sweep*sweep)*(1.-smoothstep(.65,1.08,abs(u)));
    let w=.00065+.0007*d+.0005*air;
    return hue*(strength*(line(dist,w)*(.74+.55*kick)+.075)
        +.038*glow(angle,spread*.68)+.95*glow(d,.029))/(.19+d*.85);
}

fn warehouse(uv: vec2f) -> vec3f {
    let height=uv.y+.32;
    let water=max(-height,0.);
    var p=vec2f(uv.x,abs(height));
    let rip=noise(vec2f(p.x*13.,p.y*230.-t*2.));
    let waves=noise(vec2f(p.x*28.,p.y*91.+t));
    p.y+=water*(rip-.5)*.34;
    p.x+=water*(waves-.5)*.21;
    var q=p-vec2f(0,.34);
    var r=length(q); var a=atan2(q.y,q.x);
    let fog=mist(p*3.8+vec2f(.2*t,-.13*t)+.6*noise(p*3.-t*.1));
    var c=(B*.33+A*.047)*fog*fog*glow(r,.79);
    let swing=.20*sin(m*.74+seed)+.12*cos(t*.48)+.38*aim;
    let side=vec2f(abs(p.x),p.y);
    let lens=vec2f(.72+.64*params.rig.x,.04+.11*params.rig.y);
    var beams=fan(vec2f(lens.x-side.x,side.y-lens.y),.58+swing,
                   .36+.12*opening+.23*bass+.15*drop,6.+floor(8.*params.rig.z+2.*sin(seed)),A,seed);
    beams+=fan(side-vec2f(.31,.038),.76+.22*sin(t*.64+seed+1.)-.32*aim,
               .51+.18*kick,8.,B*1.45,2.);
    beams+=fan(vec2f(1.49-side.x,side.y-.022),.29-.125*cos(m),
               .13+.09*body,4.,C,.4)*(.15+.45*air+1.*hats);
    c+=beams*(.09+1.75*fog*fog)*(.12+.53*opening+.92*body+.5*drop);
    // Eclipse interrupts the beams. Broken arcs rotate independently.
    let rad=.23+.095*params.rig.z+.028*kick+.014*bass;
    let rim=r-rad;
    c*=smoothstep(-.004,.005,rim);
    c+=mix(B,C,.5+.5*sin(a*2.+t))*glow(rim,.065)*.32;
    c+=mix(C,A,.5+.5*cos(a-m))*line(rim,.0027)*(1.3+.9*kick);
    for(var i=1;i<=4;i++) {
        let j=f32(i);
        let s=a*(3.+j)+m*(remainder(j,2.)-.5)*2.+j*8.;
        c+=mix(A,C,remainder(j,2.))*line(rim-j*.016-.002*j*j,.0013)
           *smoothstep(.21,.32,sin(s))*(.41+.35*air);
    }
    // Each kick launches a segmented wave from the occluding disc.
    let wave = rim-.54*pulse;
    let slices = smoothstep(-.3,.1,cos((6.+floor(params.rig.y*17.))*a+aim*7.));
    c+=mix(A,C,hats)*line(wave,.0025+.002*hats)*slices
       *opening*(1.-pulse)*(.22+.44*bass+.55*drop);
    let cells=abs(fract(p.x*31.)-.5);
    c+=A*glow(p.y-.014,.002)*smoothstep(.37,.39,cells)*(.4+air);
    c+=C*glow(p.y,.019)*glow(p.x,.44)*.38;
    if(height<0.) { c*=.54*(.3+1.3*rip)*exp(-water*1.8); }
    return c;
}

// Successive gates in perspective. The travel variable is the integral
// of the music, which moves the camera without jumping it on a transient.
fn passage(p: vec2f) -> vec3f {
    var c=vec3f(0);
    let path=m*1.38;
    for(var i=0;i<select(17,9,lite);i++) {
        let z=f32(i)+1.-fract(path);
        let gateId=floor(path)+f32(i);
        var q=p*z+vec2f(sin(z*.39+t*.39),cos(z*.37+t*.29))*z*(.09+.23*params.rig.x);
        q=turn(.26*aim+(.36*params.rig.y-.18)*gateId+.24*sin(gateId*.37+seed)+.24*sin(t*.3))*q;
        let angle=atan2(q.y,q.x);
        let count=4.+2.*floor(remainder(seed,3.));
        let theta=fold(angle,count);
        let edge=length(q)*cos(theta);
        let d=(edge-1.27-.16*kick)/max(z,.1);
        let strips=sin((16.+48.*params.rig.z)*theta+gateId*.2);
        var hue=mix(A,B,.5+.5*cos(gateId*.45+seed));
        if(remainder(gateId,4.)<1.) { hue=C; }
        let chase=glow(z-(1.-pulse)*9.,1.2);
        let fade=smoothstep(0.,1.,z)*exp(-.14*z)*(.64+.36*opening+chase*(.9+hats)*opening);
        c+=fade*hue*(line(d,.0015+.003/(z+.1))*(.85+.6*bass)
          +line(d-.055/z,.00095)*smoothstep(-.2,.1,strips)
          +.25*glow(d,.093)*(.45+.5*air));
        c+=hue*glow(theta-tau/count*.5,.008)*glow(d,.21)*fade*.68;
    }
    return c;
}

fn bloom(inputPos: vec2f) -> vec3f {
    var p=inputPos;
    p=turn(.13*m+.19*aim)*p;
    var r=length(p); let phi=atan2(p.y,p.x);
    var a=fold(phi,6.+2.*floor(remainder(seed,4.)));
    var q=vec2f(cos(a),sin(a))*r*(1.46-.13*kick);
    var c=vec3f(0);
    var scale=1.;
    for(var i=0;i<select(7,5,lite);i++) {
        let j=f32(i);
        q=abs(q);
        q-=vec2f(.42+.15*cos(t*.43+seed)+.075*aim,.14+.05*opening+.105*sin(.32*m));
        q=turn(.77+.4*params.rig.y+.34*sin(.37*t+j*.2)+.07*bass)*q;
        let zoom=1.28+.23*params.rig.x;
        q*=zoom;
        scale*=zoom;
        let d=length(q)-(.16+.18*params.rig.z)-.07*sin(j+m*.86);
        var hue=mix(B,A,.5+.5*sin(1.2*j+t*.42+seed));
        if(i==2 || i==5) { hue=C; }
        c+=hue*(line(d,.003*scale)*.51+.1*glow(d,.13))*(.62+body*.7);
        c+=hue*(.16+.42*hats)*glow(q.x,.009*scale)*glow(q.y,.18)*(.6+air);
    }
    return c*glow(r,.91);
}

fn silk(inputPos: vec2f) -> vec3f {
    var p=inputPos;
    var c=vec3f(0);
    p=turn(.21*sin(t*.19+seed))*p;
    let x=p.x;
    let strands=select(42,14,lite);
    let crest=opening*glow(abs(x)-pulse*1.8,.21);
    for(var i=0;i<strands;i++) {
        let z=f32(i)/f32(strands-1);
        let w=x*(1.6+1.6*params.rig.x)+z*(2.+4.*params.rig.y)+m*.52;
        var y=.28*sin(w)+.22*cos(w*1.51-z*7.+t*.51)
            +.133*sin(x*4.-t*.39+z*7.)+(.51+.35*aim+.39*crest)*(z-.5);
        y+=.08*(.3+bass)*sin(x*7.+z*4.+m*2.)+.04*air*sin(z*12.+x*17.+t);
        let d=p.y-y*(1.+.29*kick);
        var hue=mix(mix(A,B,smoothstep(.12,.55,z)),C,smoothstep(.52,.95,z));
        c+=hue*(line(d,.0013)*(.25+.18*body)+.017*glow(d,.073))
            *(.75+.25*cos(z*(25.+48.*params.rig.z)+m*2.)+crest*(.6+hats))*select(1.,1.7,lite);
    }
    return c*(.6+.6*glow(x,1.));
}

fn reactor(p: vec2f) -> vec3f {
    var r=max(length(p),.0001);
    var a=atan2(p.y,p.x);
    var c=vec3f(0.);
    for(var i=0;i<select(9,6,lite);i++) {
        let j=f32(i);
        let radius=.16+select(.112,.166,lite)*j+(.012+.052*params.rig.x)*bass*sin((2.+floor(5.*params.rig.z))*a+t+j);
        var f=fold(a+.44*aim+(remainder(j,2.)-.5)*m/(j*(.14+.52*params.rig.y)+1.)+seed+j,3.+remainder(j,4.));
        let u=f*(9.+j*2.);
        let d=r-radius;
        let bits=step(.48,hash(vec2f(floor(u*5.),j)));
        let seg=smoothstep(.07,.1,f)*(1.-smoothstep(.8,.88,f*(3.+remainder(j,4.))/3.14));
        var hue=mix(B,A,.5+.5*cos(j+seed));
        if(i==1||i==6) { hue=C; }
        c+=hue*seg*(.55+.45*opening+1.3*opening*glow(radius-pulse,.08))*(line(d,.0026)*.75+line(d+.033,.0015)
           +glow(d+.015,.012)*bits*(.28+.91*hats)
           +glow(d-.03,.003)*step(.35,fract(u))*kick);
    }
    c+=A*line(r-.083-.06*kick,.004)+C*glow(r,.09)*(.28+drop);
    return c;
}

// Four bilinear reads reconstruct a smooth cubic B-spline. The simulation
// can stay small without stair-stepping the curves on a big display.
fn current(uv: vec2f) -> vec4f {
    if lite { return textureSampleLevel(auxiliary,filtering,uv,0.); }
    let res=vec2f(textureDimensions(auxiliary));
    let p=uv*res-.5;
    let f=fract(p);
    let g=1.-f;
    let a=g*g*g/6.;
    let d=f*f*f/6.;
    let left=a+(4.+f*f*(3.*f-6.))/6.;
    let lo=(floor(p)+.5-a/left)/res;
    let hi=(floor(p)+1.5+d/(1.-left))/res;
    return mix(
        mix(textureSampleLevel(auxiliary,filtering,hi,0.),
            textureSampleLevel(auxiliary,filtering,vec2f(lo.x,hi.y),0.),left.x),
        mix(textureSampleLevel(auxiliary,filtering,vec2f(hi.x,lo.y),0.),
            textureSampleLevel(auxiliary,filtering,lo,0.),left.x),
        left.y);
}

// Follow dye boundaries through the current. The velocity field refracts
// a second sample, producing new creases when wakes collide.
fn flux(uv: vec2f) -> vec3f {
    let ink=current(uv*.96+.02);
    let flow=(ink.ba*255.-128.)/108.;
    let speed=length(flow);
    let dye=ink.rg;
    let depth=length(dye);
    let ratio=ink.r/(ink.r+ink.g+.005);
    let bend=flow*(.095+.055*body)+vec2f(-flow.y,flow.x)*(.07+.08*bass);
    let refraction=current(uv*.96+.02+bend);
    let interference=length(refraction.rg)-depth;
    let level=depth*(7.8+1.4*drop)+interference*(3.+2.*body)+flow.x-flow.y;
    let contour=abs(fract(level+.5)-.5);
    let width=clamp(fwidth(level)*.48,.013,.15);
    let edge=glow(contour,width)+.16*glow(contour,width*4.);
    let caustic=glow(interference,.016)*smoothstep(.05,.55,speed);
    let trace=glow(fract(level*2.5+.5)-.5,width*1.35);
    let sweep=glow(depth-(.21+.48*kick),.036);
    let pigment=mix(B,A,smoothstep(.08,.92,ratio));
    let hue=mix(pigment,C,smoothstep(.14,.8,speed+interference));
    let core=(.59+.75*speed+.52*kick)*edge+.13*depth+.35*caustic;
    let laser=mix(C,A,ratio)*(.56*sweep+.6*air*trace);
    let sparks=vec3f(.86,.93,1.)*(caustic+abs(interference)*2.)*edge*(1.+air);
    return (hue*core+laser+sparks)*smoothstep(.048,.29,depth)*(.85+.24*body+.28*kick+.3*drop);
}

@fragment
fn scene_fs(@builtin(position) pos:vec4f) -> @location(0) vec4f {
    let res=params.size.xy;
    let scene=i32(params.size.z);
    let clockData=params.clock;
    let sound=params.audio;
    let mixData=params.mixData;
    let uv=pos.xy/res;
    var p=(uv-.5)*2.*vec2f(res.x/res.y,-1.);
    t=clockData.x; m=clockData.y*(.66+.72*params.rig.w); seed=clockData.z;
    drive=mixData.y;
    bass=sound.x; body=sound.y; air=sound.z;
    kick=sound.w*(.44+.56*drive); drop=mixData.x;
    lite=params.look.w>.5;
    aim=params.groove.x*(.55+.45*drive);
    hats=params.groove.y;
    pulse=params.groove.z;
    opening=params.groove.w;
    pigments();
    var color:vec3f;
    if(scene<0) { color=flux(uv); }
    else if(scene==0) { color=warehouse(p); }
    else if(scene==1) { color=passage(p); }
    else if(scene==2) { color=bloom(p); }
    else if(scene==3) { color=silk(p); }
    else if(scene==4) { color=reactor(p); }
    else if(scene==5) { color=monolith(p); }
    else if(scene==6) { color=canopy(p); }
    else if(scene==7) { color=faultline(p); }
    else { color=braid(p); }
    if !lite && scene>=0 {
        let dust=p*vec2f(110.,85.)+vec2f(t*.6,t*1.7);
        let spark=hash(floor(dust));
        color+=mix(A,C,spark)*smoothstep(.97,1.,spark)*glow(length(fract(dust)-.5),.072)*(.25+air);
    }
    if scene>=0 { color*=.84+.16*opening; }
    color*=1.-.57*smoothstep(.36,1.39,length((uv-.5)*2.));
    color=1.-exp(-color*(.82+.51*drive));
    color=pow(max(color,vec3f(0)),vec3f(.83));
    let dt=mixData.w;
    var echo=turn((select(.0035*sin(.45*t),0.,scene==0))*dt)*(uv-.5);
    echo*=1.-(.002+.006*kick+.009*clockData.w)*dt;
    let last=textureSampleLevel(memoryTex,filtering,echo+.5,0.).rgb;
    // Amber phosphor decays more slowly than the full-colour scene.
    // Shorten the trails on moving solid surfaces to preserve occlusion.
    let decay=mix(.93+.012*drive,.8+.062*drive,params.look.x)*select(1.,.89,scene>=5);
    let keep=pow(decay,dt)*mixData.z;
    color=max(color,last*keep*select(1.,.79,scene<0)-.004);
    if params.wipe>0. && mixData.z>0. {
        // Open over one beat. The old scene is already in the feedback
        // texture, so draw only the incoming one.
        let edge=shutter(uv,scene);
        let reveal=smoothstep(edge-.052,edge+.052,1.08*(1.-params.wipe));
        color=mix(last*pow(.988,dt),color,reveal);
    }
    if !lite { color+=vec3f(.024*(hash(pos.xy+fract(t)*107.)-.5)); }
    return vec4f(color,1.);
}
