use mirrorbeat::{
    planner::Span,
    timeline::{Frame, Timeline},
};

#[test]
fn export_and_preview_choose_the_same_photo_at_cut_boundaries() {
    let spans = [
        Span {
            start: 0.0,
            end: 0.5,
        },
        Span {
            start: 0.5,
            end: 1.25,
        },
    ];
    let timeline = Timeline::new(&spans).unwrap();
    assert_eq!(timeline.photo_at(0.4999), 0);
    assert_eq!(timeline.photo_at(0.5), 1);
    assert_eq!(timeline.photo_at(10.0), 1);
    assert_eq!(
        timeline.frames(2).unwrap().collect::<Vec<_>>(),
        [
            Frame {
                time: 0.0,
                photo: 0
            },
            Frame {
                time: 0.5,
                photo: 1
            }
        ]
    );
}

#[test]
fn short_videos_have_one_frame_and_invalid_plans_are_rejected() {
    let spans = [Span {
        start: 0.0,
        end: 0.001,
    }];
    let timeline = Timeline::new(&spans).unwrap();
    assert_eq!(timeline.frames(30).unwrap().count(), 1);
    assert!(timeline.frames(0).is_err());
    assert!(Timeline::new(&[]).is_err());
    assert!(Timeline::new(&[
        Span {
            start: 0.0,
            end: 1.0
        },
        Span {
            start: 2.0,
            end: 3.0
        }
    ])
    .is_err());
    assert!(Timeline::new(&[Span {
        start: 0.0,
        end: f64::INFINITY
    }])
    .is_err());
}
