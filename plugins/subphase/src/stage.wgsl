// The stage shares Subphase's pigments, feedback and final glass. Distances
// are in half-screen heights, including in the ultrawide Night Drive sky.
fn pixel() -> f32 {
    return 2. / params.size.y;
}

// Reveal from the incoming scene's focal point. The iris is round even
// on a wide stage. Canopy opens from above and Faultline splits in two.
fn shutter(uv: vec2f, scene: i32) -> f32 {
    let d = abs(uv*2.-1.);
    if scene==0 || scene==2 || scene==4 || scene==8 {
        return length(d*params.size.xy)/length(params.size.xy);
    }
    if scene==6 { return .68*uv.y + .32*d.x; }
    if scene==7 { return .86*d.x + .14*d.y; }
    return mix(d.x, d.y, smoothstep(.22, .78, params.rig.y));
}

// Monolith. Intersect each slab in its own local space. Only the nearest
// surface gets shaded, so the stack can open, twist and occlude itself
// without a ray-marching loop or a depth buffer.
fn monolith(inputPos: vec2f) -> vec3f {
    let aspect = params.size.x/params.size.y;
    let floorY = -.67;
    let water = max(0., floorY - inputPos.y);
    var p = vec2f(inputPos.x/max(.01, min(1., aspect/.90)), floorY + abs(inputPos.y - floorY));
    let ripple = noise(vec2f(p.x*23., p.y*172. - t*1.6));
    p.y += water * (ripple - .5) * .28;
    p.x += water * (noise(vec2f(p.x*31., p.y*68. + t)) - .5) * .21;
    let haze = mist(p*vec2f(2.2, 3.1) + vec2f(t*.22, -.15*t));
    let spot = glow(p.x, .69) * glow(p.y-.05, .72);
    var c = (A*.22 + B*.76) * spot * haze * haze * (.9 + .55*opening + .7*drop);

    // Recessed strip lights cast narrow shafts behind the silhouette.
    let x = abs(p.x) - .08*p.y;
    let lane = floor(x*7. + .5);
    let stripe = x - lane/7.;
    let side = smoothstep(.44, .87, x) * (1.-smoothstep(1.1, 1.75, x));
    let chase = glow(lane - 4. - pulse*8., 1.3)*opening;
    let power = side*(.045 + .12*body + .32*chase + .36*hats) * (.4 + haze);
    c += mix(B, A, .5 + .5*sin(lane*3.1 + m)) * power
        * (line(stripe, max(.0016, pixel()*.52)) + .29*glow(stripe, .035))
        * smoothstep(-.68, -.52, p.y) * (1. - smoothstep(.39, 1., p.y));
    c += C * line(p.y - floorY, .0025) * glow(p.x, .71) * (.33 + bass);
    c += A * glow(p.y - floorY, .08) * glow(p.x, .44) * (.22 + .44*kick);

    let eye = vec3f(0., .58 + .28*sin(t*.31), -4.);
    let ray = vec3f(p.x, p.y - .16 - eye.y, 4.);
    let count = select(9, 5, lite);
    let halfCount = f32(count-1)*.5;
    let spacing = (.425 + .042*opening + .052*kick + .034*drop) / halfCount;
    let width = .394 + .102*params.rig.x;
    let extent = vec3f(width, .183/halfCount, width);
    var nearest = 2.;
    var point = vec3f(0.);
    var face = vec3f(0.);
    var slice = 0;
    for (var i=0; i<count; i++) {
        let j = f32(i) - halfCount;
        let wake = params.rows[i].w;
        let angle = .21*m + 2.3*params.rig.y + .16*j*sin(.47*t)
            + (.22 + .25*params.rig.z)*sin(.78*j - m*.62) + .14*wake;
        let spin = turn(angle);
        let origin = spin * (eye.xz - vec2f(.049*sin(j*.7 + m*.6), 0.));
        let dir = spin * ray.xz;
        let o = vec3f(origin.x, eye.y - j*spacing, origin.y);
        let d = vec3f(dir.x, ray.y, dir.y);
        let inv = select(vec3f(-1.), vec3f(1.), d>=vec3f(0.)) / max(abs(d), vec3f(.00001));
        let lo = -o*inv - extent*abs(inv);
        let hi = -o*inv + extent*abs(inv);
        let enter = max(lo.x, max(lo.y, lo.z));
        if enter <= min(hi.x, min(hi.y, hi.z)) && enter < nearest {
            nearest = enter;
            slice = i;
            point = o + d*enter;
            face = step(vec3f(enter), lo);
        }
    }
    if nearest < 2. {
        let level = params.rows[slice];
        let u = select(point.x, point.z, face.x>.5);
        let edge = width - abs(u);
        let h = extent.y - abs(point.y);
        let lip = select(h, min(width-abs(point.x), width-abs(point.z)), face.y>.5);
        let metal = (.027 + .062*face.x + .042*face.y) * (.52 + .48*haze);
        let hue = mix(A, B, .5+.5*cos(f32(slice)*.76 + .42*t));
        let flash = mix(A, C, smoothstep(.16, .87, level.w));
        let fillet = max(.0015, pixel()*.57);
        let chaseU = u - .39*sin(m + f32(slice)*.63);
        let slots = smoothstep(.31, .46, abs(fract(27.*u) - .5));
        let trim = .24 + .38*level.x + .54*level.w + .39*glow(chaseU, .11);
        c = B*metal + hue*(.19 + level.y*.18)*glow(lip, .027);
        c += flash * line(lip - .006, fillet) * trim;
        if face.y < .5 {
            c += hue * (line(edge, fillet)*.44 + line(h-.016, fillet*.61)*.17);
            c += flash * slots * glow(point.y, .007) * (.15 + 1.4*level.z) * glow(chaseU, .21);
        } else {
            c += hue * glow(lip-.034, .003) * .24;
        }
    }
    if water > 0. { c *= .58 * (.24 + 1.2*ripple) * exp(-water*4.); }
    return c;
}

// Canopy. Each pair of hinged battens hangs in a different plane. A kick
// travels away from the viewer through the motor banks and their floor spots.
fn canopy(p: vec2f) -> vec3f {
    let fog = mist(p*vec2f(2.6, 3.9) + vec2f(t*.13, -t*.17));
    let vanishing = vec2f(.16*sin(t*.38), -.18 + .04*cos(t*.27));
    let q = p - vanishing;
    let halfSpan = 1.14 + .37*params.rig.x;
    let count = select(12, 6, lite);
    var c = (B*.38 + A*.086)*fog*fog * glow(length(q), .61);
    for (var i=0; i<count; i++) {
        let row = f32(i)/f32(count-1);
        let plane = 1.34/(1. + 5.2*row);
        let lag = params.rows[i*select(2, 4, lite)];
        let wave = row*(5.6 + 4.*params.rig.y) - .84*m;
        let bank = .16*sin(t*.49 + row*4.) + .048*aim;
        let v = turn(bank)*q/plane;
        let u = abs(v.x);
        // Most pixels fall outside the more distant banks. Leave room for
        // sideways sweeps and the soft spill around the landing spots.
        if u>halfSpan+.65 || v.y< -1.05 { continue; }
        let hinge = .59 + .23*sin(wave) + .088*lag.x;
        let wing = (.21 + .24*opening)*cos(wave + .4) + .13*lag.w;
        let inner = .043 + .086*params.rig.z + .051*kick + .07*(.5+.5*cos(wave));
        let y = hinge + wing*(u-inner);
        let tip = hinge + wing*(halfSpan-inner);
        let w = max(.0026, pixel()*.55/plane);
        let lamp = vec2f(u-halfSpan, v.y-tip);
        let height = max(.16, tip+.57);
        let d = clamp(-lamp.y/height, 0., 1.);
        let landing = .27 + .86*cos(wave*.71 + .42*t) + .37*aim;
        // Fold the complete path, including a sweep through the opposite wing.
        let beam = u - abs(mix(halfSpan, landing, d));
        let cone = (.018 + .097*d)*(.8 + .5*lag.y);
        let power = .13 + .36*lag.x + .64*lag.w + .35*hats;
        let hue = mix(A, B, .5 + .5*cos(row*6. + t*.37));
        let head = mix(hue, C, smoothstep(.1, .84, lag.w));
        let dim = plane*(.34 + .41*power);

        // The narrow core lives inside a much softer sheet of illuminated air.
        if v.y> -.59 && lamp.y<.01 {
            let shaft = (glow(beam, cone) + .32*glow(beam, cone*2.7)) * (.12 + fog*fog);
            let laser = line(beam, w + .002*d) * (.11 + .16*hats);
            let shutter = smoothstep(-.59, -.53, v.y)*(1.-smoothstep(-.01, .01, lamp.y));
            c += head*(shaft + laser)*shutter*dim*(.18 + .78*opening + .56*drop);
        }
        if abs(v.y+.57)<.48 {
            let pool = glow(v.y+.57, w*2.4)*glow(u-abs(landing), .154);
            c += head*pool*dim*(.36 + .86*opening);
            c += hue*glow(v.y+.57, .086)*glow(u-abs(landing), .18)*dim*.24;
        }

        let span = smoothstep(inner-w, inner+w, u)*(1. - smoothstep(halfSpan-w, halfSpan+w, u));
        let strip = v.y-y;
        let runner = glow(u - mix(inner, halfSpan, pulse), .13)*opening;
        let segments = .55 + .45*smoothstep(.04, .16, fract((u-inner)*11.));
        c += hue*span*dim*(line(strip, w)*segments*(.87 + runner) + .14*glow(strip, .047));
        c += head*glow(length(lamp), .019)*dim*(1.9 + 1.6*lag.w);
        c += C*glow(length(vec2f(u-inner, v.y-hinge)), .015)*dim*(.81 + hats);
        if !lite {
            let cable = min(abs(u-inner), abs(u-halfSpan));
            c += B*glow(cable, w*.57)*smoothstep(.0, .018, strip)*.17*plane;
            c += hue*span*line(strip-.024, w*.53)*dim*.14;
        }
    }
    return c;
}

// Faultline. Draw from the horizon towards the camera. Each contour hides
// the slopes behind it. The newest sound enters at the far end of the rift.
fn faultline(inputPos: vec2f) -> vec3f {
    let p = turn(.053*sin(t*.27))*inputPos;
    let origin = .21*sin(t*.31);
    let fog = mist(p*3. + vec2f(.11*t, -.16*t));
    let sky = glow(p.y-.05, .28)*(.08 + .56*fog*fog);
    let split = p.x-origin;
    var c = (B + .23*A)*sky;
    c += A*glow(p.y-.046, .003)*glow(split, .94)*(.32 + .39*bass);
    c += C*line(split, max(.0012, pixel()*.52))*glow(p.y-.062, .22)*(.33 + .42*kick);
    c += A*glow(length(vec2f(split, p.y-.048)), .053)*(.62 + .61*opening);
    let count = select(32, 16, lite);
    for (var i=0; i<count; i++) {
        let depth = f32(i)/f32(count-1);
        let history = params.rows[i*select(1, 2, lite)];
        let z = depth*(.45 + .55*depth);
        let drift = m*.33 - depth*3.4;
        let x = (p.x-origin + .22*z*sin(drift))/(.73 + z*1.41);
        let flank = abs(x);
        let ridge = .56 + .19*sin(drift*1.4) + .21*params.rig.x;
        let peak = glow(flank-ridge, .28 + .13*params.rig.y);
        let rock = sin(9.*x + drift)*.16 + sin(x*19. - drift*2.7)*.09
            + sin(37.*x + drift*3. + 2.6*sin(8.*x))*(.044 + .045*history.z);
        let lift = .47 + .38*history.x + .19*history.y + .11*history.w;
        let height = max(0., (.68 + rock)*peak + .11 + .44*rock)
            * lift * smoothstep(.02, .44, flank);
        // Compress only the tallest peaks, leaving some sky at the drop.
        let elevation = height*(.94 + .38*z);
        let high = max(0., elevation - .55);
        let y = .042 - 1.13*z + elevation - high*high/(.45 + high);
        let delta = p.y-y;
        let w = clamp(fwidth(delta)*.47, .0013, .011);
        // Outside a crest's halo the row is empty above and opaque below.
        if abs(delta)>.14 {
            if delta<0. { c = vec3f(0.); }
            continue;
        }
        let seam = glow(flank, .018);
        let scan = glow(flank - .17 - pulse*1.4, .078)*opening;
        let hue = mix(B, A, smoothstep(.05, .71, height + .33*history.x));
        let light = mix(hue, C, clamp(seam + .59*history.w + .50*scan, 0., 1.));
        let power = .20 + .37*height + .26*history.y + .27*history.w + .44*scan + .61*seam;
        let face = hue*glow(delta, .032)*(.024 + .068*history.x);
        let dots = glow(fract(x*(21.+floor(18.*params.rig.z))+.5)-.5, .091);
        let contour = line(delta, w)*(.72 + .52*dots + .57*hats);
        // A little light carries over each crest. Keep the valleys black.
        c = mix(face, c, smoothstep(-w, w, delta));
        c += light * contour * power * (.52 + .52*depth);
    }
    return c;
}

// Braid. A closed cable winds twice around a torus. At a given screen
// angle there are two possible strands. Project onto each centreline,
// build its local surface normal, then resolve the over/under crossings.
fn braid(inputPos: vec2f) -> vec3f {
    let roll = .22*sin(.31*t) - .16*m;
    // Fit the spinning cable to the display axes. A vertical panel gets
    // a tall knot, a wide stage gets a broad one, with room for the halo.
    let aspect = params.size.x/params.size.y;
    let fit = vec2f(min(aspect, 1.14 + .26*params.rig.x), min(1., aspect*1.4));
    let p = turn(roll)*(inputPos/fit);
    if dot(p,p)<.000001 { return vec3f(0.); }
    let theta = atan2(p.y, p.x);
    let lobes = select(1.5, 2.5, params.rig.z>.72);
    let twist = .39*m + 5.*params.rig.y;
    let swell = .205 + .031*sin(t*.7) + .032*bass;
    let tubeRadius = .082 + .012*body + .014*kick;
    let w = max(.0018, pixel()*.73);
    let light = normalize(vec3f(.57*sin(.44*t), .76, .64));
    var aura = vec3f(0.);
    var surface = vec3f(0.);
    var nearest = -1.;
    var coverage = 0.;
    for (var i=0; i<2; i++) {
        var a = theta + tau*f32(i);
        var centre = vec3f(0.);
        var tangent = vec3f(0.);
        for (var j=0; j<select(4, 3, lite); j++) {
            let phase = a*lobes + twist;
            let radius = .52 + swell*cos(phase);
            let slope = -swell*lobes*sin(phase);
            let ray = vec2f(cos(a), sin(a));
            centre = vec3f(ray*radius, .30*sin(phase));
            tangent = vec3f(ray*slope + vec2f(-ray.y, ray.x)*radius, .30*lobes*cos(phase));
            let stepAlong = dot(p-centre.xy, tangent.xy)/dot(tangent.xy, tangent.xy);
            a += clamp(stepAlong, -.46, .46);
        }
        let diff = p - centre.xy;
        let dist = length(diff);
        let edge = dist - tubeRadius;
        let hue = mix(A, B, .5 + .5*sin(a*1.5 + .49*m));
        let chase = glow(sin(a - .69*m + .44*aim), .16);
        let filament = mix(hue, C, .28 + .66*chase);
        let depth = .68 + .86*centre.z;
        aura += hue*depth*(.105*glow(edge, .072) + .032*glow(edge, .22));
        if !lite {
            let satellite = edge - .041 - .017*sin(a*6. - m);
            aura += filament*line(satellite, .71*w)*(.11 + .16*hats + .31*chase)*depth;
        }
        if edge > w { continue; }
        let side = normalize(vec3f(-tangent.y, tangent.x, 0.));
        let across = clamp(dot(diff, side.xy)/tubeRadius, -1., 1.);
        let facing = sqrt(max(0., 1.-across*across));
        let normal = side*across + cross(normalize(tangent), side)*facing;
        let z = centre.z + tubeRadius*normal.z;
        if z <= nearest { continue; }
        nearest = z;
        coverage = 1.-smoothstep(-w, w, edge);
        let winding = asin(across) + a*2. + .44*sin(3.*a + twist) - .84*m;
        let grooves = cos(6.*winding);
        let shine = pow(max(0., dot(normal, light)), 23.);
        let fresnel = pow(1.-clamp(normal.z, 0., 1.), 2.);
        let metal = .045 + .12*max(0., normal.y) + .13*fresnel;
        let band = glow(sin(winding*3.), .16 + .08*air);
        let rings = glow(sin(53.*a + m), .28);
        surface = hue*metal*(.69 + .31*grooves) + (A+B)*shine*.56;
        surface += filament*band*(.38 + .47*opening + chase*(.84 + .72*kick));
        surface += C*rings*(.057 + .31*hats)*facing;
        surface += hue*line(edge, w)*(.50 + .46*bass);
        surface *= depth;
    }
    return mix(aura*smoothstep(.03, .15, length(p)), surface, coverage);
}
