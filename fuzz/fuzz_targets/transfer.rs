//! Any transfers to the second vector unit: data, programs, which then run, and what they send to be drawn. One that
//! comes in two parts, and stops at each whole picture, does the same as in one.
#![no_main]
use libfuzzer_sys::fuzz_target;
use sfex3_fuzz::Input;
use sfex3_pak::{
    gif::Gif,
    gs::Gs,
    vif::{Sieve, Vif},
    vu::Vu,
};
use std::cell::RefCell;

// Two processors, used again: their tables take long to make.
thread_local!(static GS: RefCell<Vec<Gs>> = RefCell::new(vec![Gs::new(), Gs::new()]));

fuzz_target!(|data: &[u8]| {
    let mut d = Input(data);
    let (cut, half) = (usize::from(d.u8()), d.u8());
    let words = d.0.as_chunks::<4>().0;
    let run = |parts: &[&[[u8; 4]]], until: bool| {
        let (mut vif, mut vu, mut gif, gs) =
            (Vif::default(), Vu::new(0x4000), Gif::default(), GS.with_borrow_mut(Vec::pop));
        let mut gs = gs.map_or_else(Gs::new, Gs::again);
        vif.until = until;
        let good = parts.iter().all(|p| {
            let mut done = vif.feed(&mut vu, Some((&mut gif, &mut gs)), p).is_ok();
            // where a picture was whole it goes on
            while done && gs.whole.take().is_some() && until {
                done = vif.feed(&mut vu, Some((&mut gif, &mut gs)), &[]).is_ok();
            }
            done
        });
        (good, vu.mem, vu.micro, gs)
    };
    let (good, mem, micro, mut gs) = run(&[words], false);
    let (a, b) = words.split_at(cut.min(words.len()));
    let mut two = run(&[a, b], true);
    assert_eq!(good, two.0);
    if good {
        assert!(mem == two.1 && micro == two.2 && gs.same(&mut two.3));
    }
    // where no program runs, what was taken out before does not matter
    let hidden = |sift: bool| {
        let (mut vif, mut vu, mut gif) = (Vif::default(), Vu::new(0x4000), Gif::default());
        let (mut sieve, mut gs) = (Sieve::default(), GS.with_borrow_mut(Vec::pop).map_or_else(Gs::new, Gs::again));
        (vif.idle, gs.blind) = (true, true);
        let good = [a, b].iter().all(|p| {
            // (whole, or as it came in two parts)
            let (start, rest) = p.split_at(usize::from(half).min(p.len()));
            sieve.part(start.as_flattened());
            sieve.part(rest.as_flattened());
            let light = sieve.end().filter(|_| sift);
            vif.feed(&mut vu, Some((&mut gif, &mut gs)), light.as_ref().map_or(p, |l| l.as_chunks().0)).is_ok()
        });
        (good, vu.mem, vu.micro, gs)
    };
    let (mut full, mut light) = (hidden(false), hidden(true));
    assert_eq!(full.0, light.0);
    if full.0 {
        assert!(full.1 == light.1 && full.2 == light.2 && full.3.same(&mut light.3));
    }
    GS.with_borrow_mut(|all| all.extend([gs, two.3, full.3, light.3]));
});
