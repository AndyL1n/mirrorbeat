use mirrorbeat::planner::{align_to_beats, uniform, Schedule, Span};

#[test]
fn beat_fit_rounds_half_to_even_and_reserves_a_beat_per_photo() {
    let grid = [0.0, 0.5, 1.0, 1.5, 2.0, 2.5];
    let mut schedule = Schedule {
        duration: 2.5,
        photos: 2,
        beats_per_photo: 2,
        holds: &[],
        fill_audio: false,
    };
    let plan = align_to_beats(&schedule, &grid, 0, true).unwrap();
    assert_eq!(plan.spans[0].end, 1.0);
    assert_eq!(plan.spans[1].end, 2.5);

    schedule.photos = 3;
    schedule.holds = &[30, 1, 1];
    let plan = align_to_beats(&schedule, &grid, 0, true).unwrap();
    assert_eq!(
        plan.spans,
        [
            Span {
                start: 0.0,
                end: 1.5
            },
            Span {
                start: 1.5,
                end: 2.0
            },
            Span {
                start: 2.0,
                end: 2.5
            },
        ]
    );
}

#[test]
fn beat_offset_keeps_intro_and_shortage_reports_the_number_of_photos_used() {
    let schedule = Schedule {
        duration: 4.0,
        photos: 3,
        beats_per_photo: 2,
        holds: &[],
        fill_audio: true,
    };
    let grid = [0.0, 0.5, 1.0, 1.5, 2.0, 2.5];
    let plan = align_to_beats(&schedule, &grid, -4, false).unwrap();
    assert_eq!(
        plan.spans,
        [Span {
            start: 0.0,
            end: 4.0
        }]
    );
    let notice = plan.notice.unwrap();
    assert!(notice.contains("只夠切 1 段") && notice.contains("減少「每張幾拍」"), "{notice}");
}

#[test]
fn uniform_uses_holds_and_clips_the_last_photo() {
    let schedule = Schedule {
        duration: 3.4,
        photos: 3,
        beats_per_photo: 2,
        holds: &[0, 4, 1],
        fill_audio: false,
    };
    let plan = uniform(&schedule, Some(120.0), None, 0.2).unwrap();
    assert_eq!(
        plan.spans,
        [
            Span {
                start: 0.0,
                end: 1.2
            },
            Span {
                start: 1.2,
                end: 3.2
            },
            Span {
                start: 3.2,
                end: 3.4
            },
        ]
    );
    assert!(plan.notice.unwrap().contains("超過音樂長度"));
}

#[test]
fn malformed_inputs_are_rejected() {
    let mut schedule = Schedule {
        duration: 1.0,
        photos: 3,
        beats_per_photo: 2,
        holds: &[],
        fill_audio: false,
    };
    assert!(align_to_beats(&schedule, &[0.0, f64::NAN], 0, false).is_err());
    assert!(align_to_beats(&schedule, &[0.0, 1.0, 0.5], 0, false).is_err());
    assert!(uniform(&schedule, Some(120.0), None, 0.0).is_err());
    schedule.holds = &[1, 2];
    assert!(uniform(&schedule, None, Some(0.1), 0.0).is_err());
    schedule.photos = 0;
    assert!(align_to_beats(&schedule, &[0.0, 1.0], 0, true).is_err());
}

#[test]
#[ignore = "手動量測 release 版排程耗時"]
fn benchmark_planner() {
    use std::{hint::black_box, time::Instant};

    let grid: Vec<_> = (0..1201).map(|i| f64::from(i) * 0.5).collect();
    let holds: Vec<_> = (0..300).map(|i| [0, 1, 3, 8][i % 4]).collect();
    let schedule = Schedule {
        duration: 600.0,
        photos: holds.len(),
        beats_per_photo: 2,
        holds: &holds,
        fill_audio: false,
    };
    let mut elapsed = [0.0; 7];
    for sample in &mut elapsed {
        let start = Instant::now();
        for _ in 0..10_000 {
            black_box(align_to_beats(black_box(&schedule), black_box(&grid), 0, true).unwrap());
        }
        *sample = start.elapsed().as_secs_f64() * 100.0;
    }
    elapsed.sort_by(f64::total_cmp);
    println!("Rust median: {:.2} µs/plan", elapsed[elapsed.len() / 2]);
}
