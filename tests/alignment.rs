use mirrorbeat::alignment::{placement, Circle, Placement, Sampling, Size};

#[test]
fn original_scale_keeps_the_source_dimensions_and_uses_whole_pixel_offsets() {
    let source = Size {
        width: 31,
        height: 20,
    };
    let canvas = Size {
        width: 32,
        height: 24,
    };
    let subject = Circle {
        x: 15.5,
        y: 10.5,
        radius: 9.6,
    };
    assert_eq!(
        placement(source, canvas, subject, None).unwrap(),
        Placement {
            size: source,
            x: 0,
            y: 2,
            sampling: Sampling::Original
        }
    );
}

#[test]
fn uses_one_scale_for_both_axes_and_explicit_resampling_modes() {
    let source = Size {
        width: 31,
        height: 21,
    };
    let subject = Circle {
        x: 15.5,
        y: 10.5,
        radius: 10.0,
    };
    let mut target = Circle {
        x: 20.0,
        y: 20.0,
        radius: 5.0,
    };
    assert_eq!(
        placement(source, source, subject, Some(target)).unwrap(),
        Placement {
            size: Size {
                width: 16,
                height: 10
            },
            x: 12,
            y: 15,
            sampling: Sampling::Area,
        }
    );
    target.radius = 20.0;
    assert_eq!(
        placement(source, source, subject, Some(target))
            .unwrap()
            .sampling,
        Sampling::Lanczos4
    );
    target.radius = f64::INFINITY;
    assert!(placement(source, source, subject, Some(target)).is_err());
}
