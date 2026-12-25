use mirrorbeat::alignment::{
    compose, overlaid, patch, placement, render, whole, Circle, Fill, Placement, Sampling, Size,
};

#[test]
fn render_averages_area_and_keeps_constant_colors_when_enlarging() {
    let from = Size {
        width: 2,
        height: 2,
    };
    let mut settings = Placement {
        size: Size {
            width: 1,
            height: 1,
        },
        x: 0,
        y: 0,
        sampling: Sampling::Area,
    };
    let source = [0, 4, 8, 4, 8, 12, 8, 12, 16, 12, 16, 20];
    assert_eq!(
        render(&source, from, settings.size, &settings, Fill::Black).unwrap(),
        [6, 10, 14],
    );
    settings.size = Size {
        width: 5,
        height: 5,
    };
    settings.sampling = Sampling::Lanczos4;
    assert_eq!(
        render(
            &[17, 82, 216].repeat(4),
            from,
            settings.size,
            &settings,
            Fill::Black
        )
        .unwrap(),
        [17, 82, 216].repeat(25),
    );
}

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

#[test]
fn whole_pictures_touch_the_nearest_edges_without_distortion() {
    let canvas = Size { width: 90, height: 160 };
    let fitted = |width, height| {
        let place = whole(Size { width, height }, canvas).unwrap();
        (place.size, place.x, place.y)
    };
    assert_eq!(fitted(300, 200), (Size { width: 90, height: 60 }, 0, 50));
    assert_eq!(fitted(10, 40), (Size { width: 40, height: 160 }, 25, 0));
    assert_eq!(whole(canvas, canvas).unwrap().sampling, Sampling::Original);
}

#[test]
fn overlaid_pictures_keep_their_shape_and_only_cover_their_own_area() {
    let (source, canvas) = (Size { width: 4, height: 2 }, Size { width: 8, height: 6 });
    let place = overlaid(source, canvas, (0.25, 0.5), 0.5).unwrap();
    assert_eq!((&place.size, place.x, place.y, &place.sampling), (&source, 0, 2, &Sampling::Original));
    let part = patch(&[9; 24], source, canvas, &place).unwrap();
    let mut frame = vec![1; 8 * 6 * 3];
    part.draw(&mut frame, canvas);
    for (index, pixel) in frame.as_chunks::<3>().0.iter().enumerate() {
        let inside = index % 8 < 4 && (2..4).contains(&(index / 8));
        assert_eq!(pixel, &[if inside { 9 } else { 1 }; 3], "{index}");
    }
    // 一半在畫面外，或整塊都在外面。
    for (x, covered) in [(1.0, 4), (-3.0, 0)] {
        let mut frame = vec![1; 8 * 6 * 3];
        let place = overlaid(source, canvas, (x, 0.5), 0.5).unwrap();
        patch(&[9; 24], source, canvas, &place).unwrap().draw(&mut frame, canvas);
        assert_eq!(frame.as_chunks::<3>().0.iter().filter(|pixel| **pixel == [9; 3]).count(), covered);
    }
}
