use dvm_run::{
    api::{FilePages, FilmRecord, decode_frame, encode_frame},
    screen::{Film, Screen},
};

const FRAME: &[u8] = include_bytes!("fixtures/desktop.film");
const PIXELS: &[u8] = &[1, 2, 3, 255, 50, 100, 200, 255];

#[test]
fn live_held_and_recorded_are_the_same_picture() {
    let frame = decode_frame::<FilmRecord>(FRAME).unwrap();
    let held = Screen::from_stop(&frame.payload, 108).unwrap();
    assert_eq!(held.picture().unwrap().unwrap().rgba, PIXELS);
    let mut live = Screen::default();
    live.apply_live(FRAME).unwrap();
    assert_eq!(live.picture().unwrap().unwrap().rgba, PIXELS);

    for split in 0..=FRAME.len() {
        let mut film = Film::default();
        film.push(0, &FRAME[..split]).unwrap();
        assert_eq!(
            film.history().bytes(),
            if split == FRAME.len() {
                split as u64
            } else {
                0
            }
        );
        film.push(0, FRAME).unwrap();
        assert!(film.frame_at(1_234_566).unwrap().is_none());
        let shown = film.frame_at(1_234_567).unwrap().unwrap();
        assert_eq!(shown.point.event, 42);
        assert_eq!(shown.screen.changed_rows().unwrap().unwrap().rgba, PIXELS);
        assert!(
            film.frame_at(u64::MAX)
                .unwrap()
                .unwrap()
                .screen
                .changed_rows()
                .unwrap()
                .unwrap()
                .rgba
                .is_empty()
        );
    }
}

#[test]
fn rejected_updates_do_not_become_the_base_of_a_later_picture() {
    let mut live = Screen::default();
    let frame = decode_frame::<FilmRecord>(FRAME).unwrap();
    for size in [0, 107, 109, u32::MAX] {
        assert!(Screen::from_stop(&frame.payload, size).is_err());
    }
    for (size, pages, more, bytes) in [
        (108, vec![0], false, &frame.payload[..3]),
        (108, vec![u64::MAX], false, &frame.payload[..]),
        (108, vec![0], true, &frame.payload[..]),
        (u64::MAX, vec![], false, &[][..]),
    ] {
        let update = encode_frame(
            &FilePages {
                size: Some(size),
                pages,
                more,
                reset: false,
            },
            bytes,
        );
        live.apply_live(FRAME).unwrap();
        assert!(live.apply_live(&update).is_err());
        assert!(live.file().is_none());
    }
    assert!(live.apply_live(&FRAME[..FRAME.len() - 1]).is_err());
    live.apply_live(FRAME).unwrap();
    assert_eq!(live.changed_rows().unwrap().unwrap().rgba, PIXELS);
}

#[test]
fn history_shares_whole_points_but_not_the_viewers_pixels() {
    let mut film = Film::default();
    assert!(film.push(1, FRAME).is_err());
    film.push(0, FRAME).unwrap();
    assert!(film.history().through(FRAME.len() as u64 - 1).is_none());
    let prefix = film.history().through(FRAME.len() as u64).unwrap();
    let mut branch = Film::new(prefix, 0);
    let mut changed = decode_frame::<FilmRecord>(FRAME).unwrap().header;
    changed.recording_ns += 1;
    changed.event += 1;
    changed.size = None;
    changed.pages.clear();
    branch
        .push(branch.read(), &encode_frame(&changed, &[]))
        .unwrap();
    assert!(
        branch
            .frame_at(u64::MAX)
            .unwrap()
            .unwrap()
            .screen
            .file()
            .is_none()
    );
    assert_eq!(film.history().len(), 1);
    assert_eq!(
        film.frame_at(u64::MAX)
            .unwrap()
            .unwrap()
            .screen
            .picture()
            .unwrap()
            .unwrap()
            .rgba,
        PIXELS
    );
    assert_eq!(
        branch
            .frame_at(1_234_567)
            .unwrap()
            .unwrap()
            .screen
            .picture()
            .unwrap()
            .unwrap()
            .rgba,
        PIXELS
    );
}
