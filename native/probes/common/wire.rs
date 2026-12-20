//! Shared boot record for the replay and automatic recovery clients.
use lk as k;
pub struct Reader(pub usize);
impl Reader {
    pub fn words<const N: usize>(&mut self) -> [usize; N] {
        let mut out = [0usize; N];
        for part in out.chunks_mut(4) {
            let r = k::input(self.0).result().unwrap();
            assert!(r.b >= part.len() * 8, "truncated LKRUN1");
            part.copy_from_slice(&[r.c, r.d, r.e, r.f][..part.len()]);
            self.0 += part.len() * 8;
        }
        out
    }
}

pub fn setup(modules: usize) -> (Reader, usize, usize) {
    let mut input = Reader(0);
    let [magic, count, trials, reserved] = input.words();
    assert_eq!(magic, usize::from_le_bytes(*b"LKRUN1\0\0"));
    assert_eq!(reserved, 0);
    assert!((1..=k::limits().a).contains(&count) && (1..=256).contains(&trials));
    for tid in 1..=count {
        let [image, arg, priority, deadline, parked] = input.words();
        assert!((1..=modules).contains(&image) && parked <= 1);
        assert_eq!(
            k::spawn_image(image, arg, priority, deadline, parked != 0)
                .result()
                .unwrap()
                .a,
            tid
        );
    }
    (input, count, trials)
}
