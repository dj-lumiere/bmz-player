use super::*;

pub(super) fn write_action_keyboard_bindings(
    input: &mut ProfileInputConfig,
    action: InputActionConfig,
    primary: Option<&str>,
    secondary: Option<&str>,
) {
    remove_action_device_bindings(input, action, "keyboard");
    if let Some(control) = primary.filter(|value| !value.is_empty()) {
        input.ui.bindings.push(action_binding_for_device(
            "keyboard",
            control,
            action,
            Some(KeyboardBindingSlotConfig::Primary),
        ));
    }
    if let Some(control) = secondary.filter(|value| !value.is_empty()) {
        input.ui.bindings.push(action_binding_for_device(
            "keyboard",
            control,
            action,
            Some(KeyboardBindingSlotConfig::Secondary),
        ));
    }
}

/// コントローラー側の E1〜E4 などを、指定したデバイス (`gamepad` / `gamepad1` / `gamepad2`)
/// の entry だけ書き換える。他のデバイスの entry は残す。
///
/// `controls` が空のとき、共通設定 (`gamepad`) は割り当てなしになる。1P / 2P の個別設定では
/// `control = ""` の entry を1件書き、共通設定を継承しない「明示的な未割り当て」を表す。
pub(super) fn write_action_gamepad_bindings(
    input: &mut ProfileInputConfig,
    action: InputActionConfig,
    device: &str,
    controls: &[String],
) {
    remove_action_exact_device_bindings(input, action, device);
    let controls: Vec<&String> = controls.iter().filter(|control| !control.is_empty()).collect();
    if controls.is_empty() && is_side_specific_gamepad_device(device) {
        input.ui.bindings.push(action_binding_for_device(device, "", action, None));
        return;
    }
    for control in controls {
        input.ui.bindings.push(action_binding_for_device(device, control, action, None));
    }
}

pub(super) fn action_binding_for_device(
    device: &str,
    control: &str,
    action: InputActionConfig,
    keyboard_slot: Option<KeyboardBindingSlotConfig>,
) -> BindingConfigEntry {
    BindingConfigEntry {
        device: device.to_string(),
        control: control.to_string(),
        keyboard_slot,
        lane: None,
        action: Some(action),
        scratch: None,
    }
}

/// Writes the buttons of an action on the shared controller row, each with its own device.
fn write_shared_action_buttons(
    input: &mut ProfileInputConfig,
    action: InputActionConfig,
    buttons: &[(String, String)],
) {
    input.ui.bindings.retain(|entry| {
        !(entry.action == Some(action) && in_controller_group(&entry.device, "gamepad"))
    });
    for (device, control) in buttons {
        input.ui.bindings.push(action_binding_for_device(device, control, action, None));
    }
}

pub(super) fn apply_action_binding(
    input: &mut ProfileInputConfig,
    action: InputActionConfig,
    slot: KeyBindingSlot,
    control: &str,
    named_device: Option<&str>,
) {
    let keyboard = read_action_keyboard_slots(input, action);
    match slot {
        KeyBindingSlot::KeyboardPrimary => {
            write_action_keyboard_bindings(
                input,
                action,
                Some(control),
                keyboard.secondary.as_deref(),
            );
        }
        KeyBindingSlot::KeyboardSecondary => {
            write_action_keyboard_bindings(
                input,
                action,
                keyboard.primary.as_deref(),
                Some(control),
            );
        }
        // The shared row keeps the controller each button was pressed on.
        _ if slot.is_shared_controller() => {
            let mut buttons = action_buttons_for_row(input, action, "gamepad");
            let button = (named_device.unwrap_or("gamepad").to_string(), control.to_string());
            let ordinal = slot.controller_ordinal();
            if ordinal < buttons.len() {
                buttons[ordinal] = button;
            } else {
                buttons.push(button);
            }
            write_shared_action_buttons(input, action, &buttons);
        }
        // 共通・1P・2P は互いの entry を消さず、編集した側だけを書き換える。
        // 2・3番目のスロットは、同じ機器の何番目かのボタンだけを入れ替える。
        _ => {
            let mut controls = action_controls_for_slot(input, action, slot.first_of_device());
            let ordinal = slot.controller_ordinal();
            if ordinal < controls.len() {
                controls[ordinal] = control.to_string();
            } else {
                controls.push(control.to_string());
            }
            write_action_gamepad_bindings(input, action, slot.device(), &controls);
        }
    }
}

pub(super) fn clear_action_binding(
    input: &mut ProfileInputConfig,
    action: InputActionConfig,
    slot: KeyBindingSlot,
) {
    let keyboard = read_action_keyboard_slots(input, action);
    match slot {
        KeyBindingSlot::KeyboardPrimary => {
            write_action_keyboard_bindings(input, action, None, keyboard.secondary.as_deref());
        }
        KeyBindingSlot::KeyboardSecondary => {
            write_action_keyboard_bindings(input, action, keyboard.primary.as_deref(), None);
        }
        _ if slot.is_shared_controller() => {
            let mut buttons = action_buttons_for_row(input, action, "gamepad");
            let ordinal = slot.controller_ordinal();
            if ordinal < buttons.len() {
                buttons.remove(ordinal);
            }
            write_shared_action_buttons(input, action, &buttons);
        }
        // 1P / 2P は明示的な未割り当てとして保存し、共通設定へ戻さない。
        _ => {
            let mut controls = action_controls_for_slot(input, action, slot.first_of_device());
            let ordinal = slot.controller_ordinal();
            if ordinal < controls.len() {
                controls.remove(ordinal);
            }
            write_action_gamepad_bindings(input, action, slot.device(), &controls);
        }
    }
}

pub(super) fn write_lane_keyboard_bindings(
    bindings: &mut Vec<BindingConfigEntry>,
    lane: LaneConfig,
    primary: Option<&str>,
    secondary: Option<&str>,
) {
    remove_lane_device_bindings(bindings, lane, "keyboard");
    if let Some(control) = primary.filter(|value| !value.is_empty()) {
        let mut entry = play_binding(control, lane);
        entry.keyboard_slot = Some(KeyboardBindingSlotConfig::Primary);
        bindings.push(entry);
    }
    if let Some(control) = secondary.filter(|value| !value.is_empty()) {
        let mut entry = play_binding(control, lane);
        entry.keyboard_slot = Some(KeyboardBindingSlotConfig::Secondary);
        bindings.push(entry);
    }
}

pub(super) fn write_scratch_keyboard_bindings(
    bindings: &mut Vec<BindingConfigEntry>,
    lane: LaneConfig,
    slots: &ScratchKeyboardSlots,
) {
    remove_lane_device_bindings(bindings, lane, "keyboard");
    for (control, direction, keyboard_slot) in [
        (
            slots.up_primary.as_deref(),
            ScratchDirectionConfig::Up,
            KeyboardBindingSlotConfig::Primary,
        ),
        (
            slots.down_primary.as_deref(),
            ScratchDirectionConfig::Down,
            KeyboardBindingSlotConfig::Primary,
        ),
        (
            slots.up_secondary.as_deref(),
            ScratchDirectionConfig::Up,
            KeyboardBindingSlotConfig::Secondary,
        ),
        (
            slots.down_secondary.as_deref(),
            ScratchDirectionConfig::Down,
            KeyboardBindingSlotConfig::Secondary,
        ),
    ] {
        if let Some(control) = control.filter(|value| !value.is_empty()) {
            let mut entry = scratch_play_binding(control, lane, direction);
            entry.keyboard_slot = Some(keyboard_slot);
            bindings.push(entry);
        }
    }
}

pub(super) fn write_scratch_gamepad_bindings_for_device(
    bindings: &mut Vec<BindingConfigEntry>,
    lane: LaneConfig,
    device: &str,
    slots: &ScratchGamepadSlots,
) {
    remove_lane_device_bindings(bindings, lane, device);
    if is_side_specific_gamepad_device(device) {
        // 番号付きへ書き込むときは wildcard を消して二重マッチを防ぐ。
        bindings.retain(|entry| {
            !(entry.device.eq_ignore_ascii_case("gamepad") && entry.lane == Some(lane))
        });
    }
    let mut written = false;
    for (control, direction) in [
        (slots.up.as_deref(), ScratchDirectionConfig::Up),
        (slots.down.as_deref(), ScratchDirectionConfig::Down),
    ] {
        if let Some(control) = control.filter(|value| !value.is_empty()) {
            let mut entry = gamepad_play_binding_for_device(device, control, lane);
            entry.scratch = Some(direction);
            bindings.push(entry);
            written = true;
        }
    }
    if !written && is_gamepad_device(device) {
        bindings.push(gamepad_play_binding_for_device(device, "", lane));
    }
}

pub(super) fn write_lane_gamepad_bindings_for_device(
    bindings: &mut Vec<BindingConfigEntry>,
    lane: LaneConfig,
    device: &str,
    controls: &[String],
) {
    remove_lane_device_bindings(bindings, lane, device);
    if is_side_specific_gamepad_device(device) {
        bindings.retain(|entry| {
            !(entry.device.eq_ignore_ascii_case("gamepad") && entry.lane == Some(lane))
        });
    }
    let mut written = false;
    for control in controls.iter().filter(|control| !control.is_empty()) {
        bindings.push(gamepad_play_binding_for_device(device, control, lane));
        written = true;
    }
    if !written && is_gamepad_device(device) {
        // コントローラーのレーンを外したときは、`control = ""` の marker で
        // 「明示的な未割り当て」を残す。選曲入力の 7K / 14K 間のフォールバックを止める。
        bindings.push(gamepad_play_binding_for_device(device, "", lane));
    }
}

pub(super) fn persist_bindings(
    input: &mut ProfileInputConfig,
    key_mode: KeyMode,
    bindings: Vec<BindingConfigEntry>,
) -> Result<(), crate::config::play_input::InheritError> {
    let config = ensure_play_mode_config(input, key_mode);
    config.inherit = None;
    config.bindings = bindings;
    Ok(())
}

pub(super) fn lane_for_target(target: KeyBindingTarget) -> LaneConfig {
    match target {
        KeyBindingTarget::Key { lane, .. } | KeyBindingTarget::Scratch { lane, .. } => lane,
        KeyBindingTarget::Action { .. } => LaneConfig::Key1,
    }
}

/// Replaces (`Some((device, control))`) or removes (`None`) the `ordinal`th controller button of
/// a lane and, on a scratch lane, of one direction. The other buttons of the lane stay as they are.
/// A shared-row button keeps the `gamepad:<id>` device it was bound with.
pub(super) fn set_lane_button(
    bindings: &mut Vec<BindingConfigEntry>,
    lane: LaneConfig,
    group: &str,
    direction: Option<ScratchDirectionConfig>,
    ordinal: usize,
    value: Option<(String, String)>,
) {
    let mut buttons = read_lane_buttons(bindings, lane, group);
    let position = nth_lane_button(&buttons, direction, ordinal);
    match (value, position) {
        (Some((device, control)), Some(index)) => {
            buttons[index] = LaneButton { device, control, direction };
        }
        (Some((device, control)), None) => buttons.push(LaneButton { device, control, direction }),
        (None, Some(index)) => {
            buttons.remove(index);
        }
        (None, None) => {}
    }
    // The row's own entries go, and so do the shared ones a side row stood in for, so no button
    // matches twice. The markers of the row go too.
    bindings.retain(|entry| {
        let own = entry.lane == Some(lane)
            && entry.action.is_none()
            && in_controller_group(&entry.device, group);
        let shared = is_side_specific_gamepad_device(group)
            && entry.lane == Some(lane)
            && entry.action.is_none()
            && entry.device.eq_ignore_ascii_case("gamepad");
        !(own || shared)
    });
    let written = !buttons.is_empty();
    for button in buttons {
        let mut entry = gamepad_play_binding_for_device(&button.device, &button.control, lane);
        entry.scratch = button.direction;
        bindings.push(entry);
    }
    if !written && is_gamepad_device(group) {
        // An explicit empty row keeps the select input from inheriting another mode's buttons.
        bindings.push(gamepad_play_binding_for_device(group, "", lane));
    }
}
