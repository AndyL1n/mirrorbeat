use mirrorbeat::onset::{envelope, HOP};

#[test]
fn silence_is_flat_and_a_transient_has_a_normalized_peak() {
    let mut waveform = vec![0.0; HOP * 20];
    assert_eq!(envelope(&waveform).unwrap(), vec![0.0; 21]);
    waveform[HOP * 10] = 1.0;
    let flux = envelope(&waveform).unwrap();
    assert!(flux[..8].iter().all(|value| *value == 0.0));
    assert!(flux[8..=11].contains(&1.0));
    assert!(flux[12..].iter().all(|value| *value == 0.0));
}
