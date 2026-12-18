use std::process::Command;

fn run(options: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pico-loopback"))
        .args(options)
        .output()
        .unwrap()
}

#[test]
fn loopback_runs_one_encoder_and_four_receivers() {
    let result = run(&["--peers", "5", "--seconds", "1", "--loss-percent", "2"]);
    assert!(result.status.success());
    let csv = String::from_utf8(result.stdout).unwrap();
    let lines = csv.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 2);
    let fields = lines[1].split(',').collect::<Vec<_>>();
    assert_eq!(fields[0], "1");
    assert_eq!(fields[1], "5");
    assert!(fields[2].parse::<usize>().unwrap() > 500);
    assert!(fields[3].parse::<usize>().unwrap() > 2000);
    assert!(fields[4].parse::<usize>().unwrap() > 0);
    assert!(fields[6].parse::<f32>().unwrap() > 0.01);
}

#[test]
fn loopback_rejects_invalid_ranges_unrecognized_and_incomplete_options() {
    for args in [
        &["--peers", "1"][..],
        &["--peers", "11"],
        &["--seconds", "0"],
        &["--kbps", "500"],
        &["--loss-percent", "101"],
        &["--seconds"],
        &["--mystery"],
    ] {
        let result = run(args);
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
    }
}
