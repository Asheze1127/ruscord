use pico_core::*;
use serde_json::{Value, json};
use std::{ffi::CString, thread, time::Duration};

fn send(v: Value) -> bool {
    let c = CString::new(v.to_string()).unwrap();
    unsafe { pico_command(c.as_ptr()) == 1 }
}

fn state() -> Value {
    let mut bytes = vec![0; 65536];
    let n = unsafe { pico_snapshot(bytes.as_mut_ptr(), bytes.len()) };
    assert!(n > 0 && bytes[n] == 0);
    let s = std::str::from_utf8(&bytes[..n]).unwrap();
    assert!(!s.contains("refresh") && !s.contains("invite"));
    serde_json::from_str(s).unwrap()
}

fn wait(f: impl Fn(&Value) -> bool) {
    for _ in 0..150 {
        if f(&state()) {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("state timed out: {}", state());
}

#[test]
fn desktop_commands_drive_real_opus_and_preserve_privacy() {
    pico_init();
    let mut buf = [0u8; 4];
    assert_eq!(unsafe { pico_snapshot(buf.as_mut_ptr(), 4) }, 0);
    assert_eq!(unsafe { pico_take_refresh(buf.as_mut_ptr(), 4) }, 0);
    assert_eq!(unsafe { pico_command(std::ptr::null()) }, 0);
    assert_eq!(state()["state"], "offline");
    assert!(!send(json!({"op":"volume","device":"foo","gain":3.0})));
    assert!(!send(
        json!({"op":"resume","endpoint":"http://localhost","refresh":"xxx"})
    ));
    assert!(send(json!({"op":"join","room":"work"})));
    wait(|s| s["error"] != "");
    assert!(send(json!({"op":"loopback"})));
    wait(|s| s["audio"] == true && s["state"] == "loopback");
    let tone: [f32; 960] = std::array::from_fn(|i| (i as f32 * 0.13).sin() * 0.2);
    let mut output = [0.0f32; 960];
    let mut peak = 0.0f32;
    for _ in 0..30 {
        unsafe { pico_input(tone.as_ptr(), tone.len()) };
        thread::sleep(Duration::from_millis(20));
        unsafe { pico_output(output.as_mut_ptr(), output.len()) };
        peak = peak.max(output.iter().copied().fold(0.0, f32::max));
    }
    assert!(peak > 0.04);
    assert!(send(json!({"op":"mute","value":true})));
    assert!(send(json!({"op":"deafen","value":true})));
    wait(|s| s["deafen"] == true);
    unsafe { pico_output(output.as_mut_ptr(), output.len()) };
    assert_eq!(output, [0.0; 960]);
    assert!(send(json!({"op":"deafen","value":false})));
    wait(|s| s["deafen"] == false && s["mute"] == true);
    assert!(send(json!({"op":"share","quality":720,"audio":true})));
    wait(|s| s["error"] != "");
    assert_eq!(state()["capture"], false);
    assert_eq!(state()["watching"], false);
    assert!(send(json!({"op":"leave"})));
    wait(|s| s["audio"] == false && s["mute"] == true);
    pico_shutdown();
}
