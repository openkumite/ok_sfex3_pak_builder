//! Runs the program without the engine: a simple renderer draws what the engine is given.
use kumite_sdk::console::{GsBlend, GsDepth};
use sfex3_pak::{
    card::Card,
    console::{Console, Disc},
    picture::Picture,
};
use std::{
    io::{Read, Seek},
    path::PathBuf,
    time::Instant,
};

struct Folder(PathBuf);
impl Disc for Folder {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.0.join(name)).ok()
    }
    fn part(&self, name: &str, from: u64, len: u32) -> Option<Vec<u8>> {
        let mut file = std::fs::File::open(self.0.join(name)).ok()?;
        file.seek(std::io::SeekFrom::Start(from)).ok()?;
        let mut data = vec![];
        file.take(len.into()).read_to_end(&mut data).ok()?;
        Some(data)
    }
}

const SIZE: [usize; 2] = [640, 448];

fn render(p: &Picture) -> Vec<u8> {
    let [w, h] = SIZE;
    let (mut color, mut depth) = (vec![[0_f32; 4]; w * h], vec![0_f32; w * h]);
    for d in &p.draws {
        let [l, t, r, b] = d.scissor.unwrap_or([0., 0., 1., 1.]);
        let clip = [l * w as f32, t * h as f32, r * w as f32, b * h as f32];
        let range = d.draw.first as usize..(d.draw.first + d.draw.count) as usize;
        for corners in p.indices[range].as_chunks::<3>().0 {
            let v = corners.map(|k| &p.vertices[k as usize]);
            let at =
                v.map(|v| [(v.pos[0] / v.pos[3] + 1.) / 2. * w as f32, (1. - v.pos[1] / v.pos[3]) / 2. * h as f32]);
            let area = (at[1][0] - at[0][0]) * (at[2][1] - at[0][1]) - (at[2][0] - at[0][0]) * (at[1][1] - at[0][1]);
            let edge = |k: usize, f: fn(f32, f32) -> f32| at.iter().map(|p| p[k]).reduce(f).unwrap_or(0.);
            let span = |k: usize| {
                (
                    edge(k, f32::min).max(clip[k]).max(0.).round() as usize,
                    edge(k, f32::max).min(clip[k + 2]).round().max(0.) as usize,
                )
            };
            let ((x0, x1), (y0, y1)) = (span(0), span(1));
            for y in y0..y1.min(h) {
                for x in x0..x1.min(w) {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let side = |a: usize, b: usize| {
                        ((at[b][0] - at[a][0]) * (py - at[a][1]) - (px - at[a][0]) * (at[b][1] - at[a][1])) / area
                    };
                    let k = [side(1, 2), side(2, 0), side(0, 1)];
                    if k.iter().any(|k| *k < 0.) {
                        continue;
                    }
                    let over = |f: &dyn Fn(usize) -> f32| (0..3).map(|i| k[i] * f(i)).sum::<f32>();
                    let z = over(&|i| v[i].pos[2] / v[i].pos[3]);
                    let n = y * w + x;
                    let pass = match d.draw.depth {
                        GsDepth::Always => true,
                        GsDepth::GreaterEqual => z >= depth[n],
                        GsDepth::Greater => z > depth[n],
                    };
                    if !pass {
                        continue;
                    }
                    let q = over(&|i| 1. / v[i].pos[3]);
                    let even = |f: &dyn Fn(usize) -> f32| over(&|i| f(i) / v[i].pos[3]) / q;
                    let mut c: [f32; 4] = std::array::from_fn(|j| even(&|i| f32::from(v[i].color[j])));
                    let look = v[0].look;
                    if let Some(t) = d.texture.as_ref().filter(|_| look[0] & 4 != 0) {
                        let texel = |n: [f32; 2]| {
                            let at: [usize; 2] = std::array::from_fn(|j| {
                                let (s, v) = (t.size[j] as i32, n[j].floor() as i32);
                                if d.draw.clamp[j] { v.clamp(0, s - 1) as usize } else { v.rem_euclid(s) as usize }
                            });
                            t.rgba[at[1] * t.size[0] + at[0]].to_le_bytes().map(f32::from)
                        };
                        let uv: [f32; 2] = std::array::from_fn(|j| even(&|i| v[i].uv[j]) * t.size[j] as f32);
                        let tex = if d.draw.nearest {
                            texel(uv)
                        } else {
                            let s = uv.map(|v| v - 0.5);
                            let f = s.map(|v| v - v.floor());
                            let get = |x: f32, y: f32| texel([s[0] + x, s[1] + y]);
                            let (a, b, e, g) = (get(0., 0.), get(1., 0.), get(0., 1.), get(1., 1.));
                            std::array::from_fn(|i| {
                                (a[i] * (1. - f[0]) + b[i] * f[0]) * (1. - f[1])
                                    + (e[i] * (1. - f[0]) + g[i] * f[0]) * f[1]
                            })
                        };
                        let (how, a) = (look[0] & 3, c[3]);
                        for i in 0..3 {
                            c[i] = match how {
                                0 => tex[i] * c[i] / 128.,
                                1 => tex[i],
                                _ => tex[i] * c[i] / 128. + a,
                            }
                            .min(255.);
                        }
                        if look[0] & 8 != 0 {
                            c[3] = match how {
                                0 => tex[3] * a / 128.,
                                2 => tex[3] + a,
                                _ => tex[3],
                            }
                            .min(255.);
                        }
                    }
                    if look[0] & 16 != 0 && c[3] <= f32::from(look[1]) {
                        continue;
                    }
                    let old = color[n];
                    let a = d.draw.fix.map_or(c[3], f32::from) / 128.;
                    if d.draw.once && old[3] >= 127.5 {
                        continue;
                    }
                    let mix = |f: &dyn Fn(f32, f32) -> f32| -> [f32; 4] {
                        std::array::from_fn(|i| if i == 3 { c[3] } else { f(c[i], old[i]).clamp(0., 255.) })
                    };
                    color[n] = match d.draw.blend {
                        GsBlend::Opaque => c,
                        GsBlend::Over => mix(&|s, o| (s - o) * a + o),
                        GsBlend::Add => mix(&|s, o| s * a + o),
                        GsBlend::Sub => mix(&|s, o| o - s * a),
                        GsBlend::Scale => mix(&|_, o| o * a),
                        GsBlend::Keep => mix(&|_, o| o),
                    };
                    if d.draw.depth_write {
                        depth[n] = z;
                    }
                }
            }
        }
    }
    color.iter().flat_map(|c| [c[0] as u8, c[1] as u8, c[2] as u8, 255]).collect()
}

/// `run PROGRAM DISC_FOLDER BEATS OUT [BEAT:BUTTONS[,BUTTONS of the next player...] ...]`: pictures and sound of a run,
/// the buttons in hex. A press lasts five beats. In the environment: EVERY (beats between the pictures), FAST (does not
/// draw the others), LIST (translated functions), CARD (a memory card's file), LOG, and RAM (the memory at the end).
fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let mut c = Console::new(&std::fs::read(&args[1])?, Box::new(Folder(args[2].clone().into())))?;
    if let Some(list) = env("LIST") {
        c.fast(&std::fs::read(list)?)?;
    }
    let card = env("CARD");
    if let Some(data) = card.as_ref().and_then(|f| std::fs::read(f).ok()) {
        c.machine.card = Card::load(&data);
    }
    c.machine.log = env("LOG").is_some();
    let every: u32 = env("EVERY").and_then(|v| v.parse().ok()).unwrap_or(60);
    let hex = |v: &str| u16::from_str_radix(v, 16).unwrap_or(0);
    let presses: Vec<(u32, Vec<u16>)> = args[5..]
        .iter()
        .filter_map(|a| a.split_once(':'))
        .map(|(beat, v)| (beat.parse().unwrap_or(0), v.split(',').map(hex).collect()))
        .collect();
    // (as the engine side has it: two pads, and the others from their first press on)
    let joined = |p| {
        presses.iter().filter(|(_, v)| v.get(p).is_some_and(|b| *b != 0)).map(|(at, _)| *at).min().unwrap_or(u32::MAX)
    };
    let since = [0, 0, joined(2), joined(3)];
    let (mut start, mut steps) = (Instant::now(), 0);
    let mut sound = vec![];
    for beat in 0..args[3].parse()? {
        let now = presses.iter().filter(|(at, _)| (*at..at + 5).contains(&beat));
        let held = |p| now.clone().filter_map(|(_, v)| v.get(p)).fold(0, |h, v| h | v);
        if let Err(e) = c.beat([0, 1, 2, 3].map(|p| (since[p] <= beat).then(|| held(p))), false) {
            println!("beat {beat}: {e:#}");
            break;
        }
        let from = sound.len();
        sound.resize(from + 800, [0.; 2]);
        c.sound(48_000, &mut sound[from..]);
        if beat % every < every - 1 {
            // (drawn all the same)
            if env("FAST").is_none() {
                c.picture()?;
            }
            continue;
        }
        let picture = c.picture()?;
        let took = start.elapsed().as_secs_f64() * 1000. / f64::from(every);
        print!("beat {beat}: {took:.2} ms, {} instructions", (c.ee.steps - steps) / u64::from(every));
        if let Some(p) = &picture {
            let new = c.machine.gs.drawn[1];
            print!(", {new} new textures, {} draws, {} triangles", p.draws.len(), p.indices.len() / 3);
            let file = std::fs::File::create(format!("{}/{beat:05}.png", args[4]))?;
            let mut png = png::Encoder::new(std::io::BufWriter::new(file), SIZE[0] as u32, SIZE[1] as u32);
            png.set_color(png::ColorType::Rgba);
            png.write_header()?.write_image_data(&render(p))?;
        }
        println!();
        (start, steps) = (Instant::now(), c.ee.steps);
    }
    let bytes: Vec<u8> = sound.iter().flatten().flat_map(|s| ((s * 32768.) as i16).to_le_bytes()).collect();
    let size = bytes.len() as u32;
    let head =
        [0x4646_4952, size + 36, 0x4556_4157, 0x2074_6d66, 16, 0x2_0001, 48_000, 192_000, 0x10_0004, 0x6174_6164, size];
    std::fs::write(format!("{}/sound.wav", args[4]), [head.map(u32::to_le_bytes).concat(), bytes].concat())?;
    if let Some(to) = card {
        std::fs::write(to, c.machine.card.save())?;
    }
    if let Some(to) = env("RAM") {
        std::fs::write(to, &c.ee.ram)?;
    }
    Ok(())
}
