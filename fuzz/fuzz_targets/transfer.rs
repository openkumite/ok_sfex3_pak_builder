//! Any transfers to the second vector unit: data, programs, which then run, and what they send to be drawn. One that
//! comes in two parts, and stops at each whole picture, does the same as in one.
#![no_main]
use libfuzzer_sys::fuzz_target;
use sfex3_fuzz::Input;
use sfex3_pak::{gif::Gif, gs::Gs, vif::Vif, vu::Vu};
use std::cell::RefCell;

// Two processors, used again: their tables take long to make.
thread_local!(static GS: RefCell<Vec<Gs>> = RefCell::new(vec![Gs::new(), Gs::new()]));

fuzz_target!(|data: &[u8]| {
    let mut d = Input(data);
    let cut = usize::from(d.u8());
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
    let (good, mem, micro, gs) = run(&[words], false);
    let (a, b) = words.split_at(cut.min(words.len()));
    let two = run(&[a, b], true);
    assert_eq!(good, two.0);
    if good {
        assert!(mem == two.1 && micro == two.2 && gs.same(&two.3));
    }
    GS.with_borrow_mut(|all| all.extend([gs, two.3]));
});
