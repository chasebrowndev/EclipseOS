// SPDX-License-Identifier: AGPL-3.0-only
use super::hardware_key;
use smithay::input::keyboard::keysyms as k;

#[test]
fn f_keys_need_no_modifier() {
    assert!(hardware_key(k::KEY_F8, true)
        .unwrap()
        .starts_with("brightnessctl"));
    assert!(hardware_key(k::KEY_F8, false).is_none());
    assert!(hardware_key(k::KEY_F1, true).unwrap().contains("set-mute"));
    assert!(hardware_key(k::KEY_F4, true).is_none());
}

#[test]
fn media_keys_work_with_modifiers() {
    assert!(hardware_key(k::KEY_XF86AudioMute, false).is_some());
}
