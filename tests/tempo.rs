use mirrorbeat::tempo::{estimate, track};

#[test]
fn estimates_constant_pulse_without_choosing_half_speed() {
    let envelope: Vec<_> = (0..800)
        .map(|frame| if frame % 20 == 5 { 1.0 } else { 0.0 })
        .collect();
    assert!((estimate(&envelope, 40.0).unwrap() - 120.0).abs() < 0.1);
}

#[test]
fn tracks_expected_spaced_pulses_and_keeps_silence_empty() {
    let envelope: Vec<_> = (0..400)
        .map(|frame| if frame % 20 == 5 { 1.0 } else { 0.0 })
        .collect();
    let beats = track(&envelope, 20.0, 100.0).unwrap();
    // 原版從最後一個超過門檻的幀回推，尾段兩拍可偏離輸入峰值。
    assert_eq!(&beats[..18], &(25..=365).step_by(20).collect::<Vec<_>>());
    assert_eq!(beats.last(), Some(&399));
    assert!(track(&[0.0; 100], 20.0, 100.0).unwrap().is_empty());
}

#[test]
fn uses_default_for_silence_and_rejects_invalid_envelopes() {
    assert_eq!(estimate(&[0.0; 100], 40.0), Ok(120.0));
    assert!(estimate(&[f64::NAN], 40.0).is_err());
    assert!(estimate(&[1.0], 0.0).is_err());
}
