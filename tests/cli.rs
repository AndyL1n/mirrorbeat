use std::process::Command;

#[test]
fn rust_binary_plans_beats_and_uniform_without_opening_media() {
    let exe = env!("CARGO_BIN_EXE_mirrorbeat");
    let beats = Command::new(exe)
        .args([
            "plan",
            "beats",
            "4",
            "2",
            "0.5,1,1.5,2,2.5",
            "--fit",
            "--fill-audio",
        ])
        .output()
        .unwrap();
    assert!(beats.status.success());
    assert_eq!(beats.stdout, b"0\t1.5\n1.5\t4\n");
    assert!(beats.stderr.is_empty());

    let uniform = Command::new(exe)
        .args(["plan", "uniform", "4", "2", "--step", "1", "--holds", "0,4"])
        .output()
        .unwrap();
    assert!(uniform.status.success());
    assert_eq!(uniform.stdout, b"0\t1\n1\t3\n");
    assert!(String::from_utf8(uniform.stderr).unwrap().contains("提示"));
}

#[test]
fn invalid_input_has_a_nonzero_exit_code_and_no_partial_output() {
    let result = Command::new(env!("CARGO_BIN_EXE_mirrorbeat"))
        .args(["plan", "beats", "4", "2", "0,NaN"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("時間遞增"));
}
