use mirrorbeat::alignment::{compose, placement, Circle, Fill, Placement, Sampling, Size};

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
fn composition_preserves_source_pixels_with_black_or_edge_fill() {
    let placement = Placement {
        size: Size {
            width: 2,
            height: 2,
        },
        x: -1,
        y: 1,
        sampling: Sampling::Original,
    };
    let canvas = Size {
        width: 2,
        height: 2,
    };
    let source = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    assert_eq!(
        compose(&source, canvas, &placement, Fill::Black).unwrap(),
        [0, 0, 0, 0, 0, 0, 4, 5, 6, 0, 0, 0],
    );
    assert_eq!(
        compose(&source, canvas, &placement, Fill::Edge).unwrap(),
        [4, 5, 6, 4, 5, 6, 4, 5, 6, 4, 5, 6],
    );
    assert!(compose(&source[..6], canvas, &placement, Fill::Black).is_err());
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
