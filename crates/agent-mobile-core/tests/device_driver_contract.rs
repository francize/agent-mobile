use agent_mobile_core::device::{Device, FakeDevice, InputEvent, Point};

#[test]
fn fake_device_accepts_platform_neutral_input_events() {
    let device = FakeDevice::default();

    device
        .inject_event(&InputEvent::Tap {
            point: Point { x: 10, y: 20 },
        })
        .unwrap();
    device
        .inject_event(&InputEvent::Drag {
            from: Point { x: 1, y: 2 },
            to: Point { x: 3, y: 4 },
            duration_ms: 250,
        })
        .unwrap();

    let actions = device.actions();
    assert_eq!(actions[0].name, "tap");
    assert_eq!(actions[0].args, ["10", "20"]);
    assert_eq!(actions[1].name, "drag");
    assert_eq!(actions[1].args, ["1", "2", "3", "4", "250"]);
}
