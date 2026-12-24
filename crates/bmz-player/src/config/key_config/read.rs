use super::*;

#[derive(Debug, Clone, Default)]
pub(super) struct KeyboardSlots {
    pub(super) primary: Option<String>,
    pub(super) secondary: Option<String>,
}

impl KeyboardSlots {
    pub(super) fn get(self, slot: KeyBindingSlot) -> Option<String> {
        match slot {
            KeyBindingSlot::KeyboardPrimary => self.primary,
            KeyBindingSlot::KeyboardSecondary => self.secondary,
            _ => None,
        }
    }
}

pub(super) fn read_keyboard_slots<'a>(
    entries: impl Iterator<Item = &'a BindingConfigEntry>,
) -> KeyboardSlots {
    let mut slots = KeyboardSlots::default();
    let mut legacy = Vec::new();
    for entry in entries {
        match entry.keyboard_slot {
            Some(KeyboardBindingSlotConfig::Primary) if slots.primary.is_none() => {
                slots.primary = Some(entry.control.clone());
            }
            Some(KeyboardBindingSlotConfig::Secondary) if slots.secondary.is_none() => {
                slots.secondary = Some(entry.control.clone());
            }
            Some(_) => {}
            None => legacy.push(entry.control.clone()),
        }
    }
    for control in legacy {
        if slots.primary.is_none() {
            slots.primary = Some(control);
        } else if slots.secondary.is_none() {
            slots.secondary = Some(control);
        }
    }
    slots
}

pub(super) fn read_lane_keyboard_slots(
    bindings: &[BindingConfigEntry],
    lane: LaneConfig,
) -> KeyboardSlots {
    read_keyboard_slots(
        bindings.iter().filter(|entry| entry.device == "keyboard" && entry.lane == Some(lane)),
    )
}

pub(super) fn read_action_keyboard_slots(
    input: &ProfileInputConfig,
    action: InputActionConfig,
) -> KeyboardSlots {
    read_keyboard_slots(
        input
            .ui
            .bindings
            .iter()
            .filter(|entry| entry.device == "keyboard" && entry.action == Some(action)),
    )
}

#[derive(Debug, Clone, Default)]
pub(super) struct ScratchKeyboardSlots {
    pub(super) up_primary: Option<String>,
    pub(super) down_primary: Option<String>,
    pub(super) up_secondary: Option<String>,
    pub(super) down_secondary: Option<String>,
}

impl ScratchKeyboardSlots {
    pub(super) fn get(self, direction: ScratchDirection, slot: KeyBindingSlot) -> Option<String> {
        match (direction, slot) {
            (ScratchDirection::Up, KeyBindingSlot::KeyboardPrimary) => self.up_primary,
            (ScratchDirection::Down, KeyBindingSlot::KeyboardPrimary) => self.down_primary,
            (ScratchDirection::Up, KeyBindingSlot::KeyboardSecondary) => self.up_secondary,
            (ScratchDirection::Down, KeyBindingSlot::KeyboardSecondary) => self.down_secondary,
            (_, _) => None,
        }
    }

    pub(super) fn set(
        &mut self,
        direction: ScratchDirection,
        slot: KeyBindingSlot,
        control: Option<String>,
    ) {
        match (direction, slot) {
            (ScratchDirection::Up, KeyBindingSlot::KeyboardPrimary) => self.up_primary = control,
            (ScratchDirection::Down, KeyBindingSlot::KeyboardPrimary) => {
                self.down_primary = control
            }
            (ScratchDirection::Up, KeyBindingSlot::KeyboardSecondary) => {
                self.up_secondary = control
            }
            (ScratchDirection::Down, KeyBindingSlot::KeyboardSecondary) => {
                self.down_secondary = control
            }
            (_, _) => {}
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct ScratchGamepadSlots {
    pub(super) up: Option<String>,
    pub(super) down: Option<String>,
}

impl ScratchGamepadSlots {
    pub(super) fn get(self, direction: ScratchDirection) -> Option<String> {
        match direction {
            ScratchDirection::Up => self.up,
            ScratchDirection::Down => self.down,
        }
    }

    pub(super) fn set(&mut self, direction: ScratchDirection, control: Option<String>) {
        match direction {
            ScratchDirection::Up => self.up = control,
            ScratchDirection::Down => self.down = control,
        }
    }
}

pub(super) fn read_scratch_keyboard_slots(
    bindings: &[BindingConfigEntry],
    lane: LaneConfig,
) -> ScratchKeyboardSlots {
    let keyboard_entries =
        || bindings.iter().filter(|entry| entry.device == "keyboard" && entry.lane == Some(lane));
    let up = read_keyboard_slots(
        keyboard_entries().filter(|entry| entry.scratch == Some(ScratchDirectionConfig::Up)),
    );
    let down = read_keyboard_slots(
        keyboard_entries().filter(|entry| entry.scratch == Some(ScratchDirectionConfig::Down)),
    );
    let mut slots = ScratchKeyboardSlots {
        up_primary: up.primary,
        down_primary: down.primary,
        up_secondary: up.secondary,
        down_secondary: down.secondary,
    };

    // scratch direction を持たない旧 profile は従来の表示順
    // (UP, DOWN, UP, DOWN) をフォールバックとして使う。
    let undirected: Vec<_> = keyboard_entries()
        .filter(|entry| entry.scratch.is_none())
        .map(|entry| entry.control.clone())
        .collect();
    for (index, control) in undirected.iter().cloned().enumerate() {
        match index {
            0 if slots.up_primary.is_none() => slots.up_primary = Some(control),
            1 if slots.down_primary.is_none() => slots.down_primary = Some(control),
            2 if slots.up_secondary.is_none() => slots.up_secondary = Some(control),
            3 if slots.down_secondary.is_none() => slots.down_secondary = Some(control),
            _ => {}
        }
    }
    if !undirected.is_empty() && slots.down_primary.is_none() {
        slots.down_primary = slots.up_primary.clone();
    }
    if !undirected.is_empty() && slots.down_secondary.is_none() {
        slots.down_secondary = slots.up_secondary.clone();
    }
    slots
}

pub(super) fn read_scratch_gamepad_slots_for_device(
    bindings: &[BindingConfigEntry],
    lane: LaneConfig,
    device: &str,
) -> ScratchGamepadSlots {
    let mut slots = ScratchGamepadSlots::default();
    let mut undirected = Vec::new();

    // 明示の direction タグを最優先する。コントロール名 (+/-) からの推測は
    // 旧 entry 向けのフォールバックで、軸極性が逆のデバイスでは当てにならない。
    for entry in bindings.iter().filter(|e| {
        device_matches_for_read(&e.device, device) && e.lane == Some(lane) && !e.control.is_empty()
    }) {
        let control = entry.control.clone();
        match entry.scratch {
            Some(ScratchDirectionConfig::Up) => slots.up = Some(control),
            Some(ScratchDirectionConfig::Down) => slots.down = Some(control),
            None => {
                if is_scratch_up_control(&control) {
                    slots.up = Some(control);
                } else if is_scratch_down_control(&control) {
                    slots.down = Some(control);
                } else {
                    undirected.push(control);
                }
            }
        }
    }

    if let Some(control) = undirected.into_iter().next() {
        if slots.up.is_none() {
            slots.up = Some(control.clone());
        }
        if slots.down.is_none() {
            slots.down = Some(control);
        }
    }

    slots
}

pub(super) fn gamepad_controls_for_lane_device(
    bindings: &[BindingConfigEntry],
    lane: LaneConfig,
    device: &str,
) -> Vec<String> {
    bindings
        .iter()
        .filter(|entry| {
            device_matches_for_read(&entry.device, device)
                && entry.lane == Some(lane)
                && !entry.control.is_empty()
        })
        .map(|entry| entry.control.clone())
        .collect()
}

/// コントローラーの1レーン分の割り当て状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaneControllerBinding {
    /// 設定がない。選曲入力では別の設定対象モードの同じレーンを継承する。
    Inherit,
    /// このレーンに割り当てたボタン。
    Explicit(Vec<String>),
    /// 明示的に割り当てを外した (`control = ""` の marker)。継承しない。
    Unassigned,
}

/// レーンのコントローラー割り当てを、継承・明示割り当て・明示的な未割り当てに分けて読む。
///
/// 1P / 2P (`gamepad1` / `gamepad2`) はその側の設定を先に見て、無ければ共通設定
/// (`gamepad`) を見る。`bindings` は marker を含む
/// [`crate::config::play_input::resolve_play_bindings_with_markers`] の結果を渡す。
pub(super) fn lane_controller_binding_in(
    bindings: &[BindingConfigEntry],
    lane: LaneConfig,
    device: &str,
) -> LaneControllerBinding {
    let mut devices = vec![device];
    if device != "gamepad" {
        devices.push("gamepad");
    }
    for device in devices {
        let entries: Vec<&BindingConfigEntry> = bindings
            .iter()
            .filter(|entry| {
                // The shared controller row also holds the buttons that name one controller.
                (entry.device.eq_ignore_ascii_case(device)
                    || (device == "gamepad"
                        && crate::input::gamepad::named_gamepad_stable_id(&entry.device)
                            .is_some()))
                    && entry.lane == Some(lane)
                    && entry.action.is_none()
            })
            .collect();
        let controls: Vec<String> = entries
            .iter()
            .filter(|entry| !entry.control.is_empty())
            .map(|entry| entry.control.clone())
            .collect();
        if !controls.is_empty() {
            return LaneControllerBinding::Explicit(controls);
        }
        if !entries.is_empty() {
            return LaneControllerBinding::Unassigned;
        }
    }
    LaneControllerBinding::Inherit
}

/// そのデバイスに直接書いた明示的な未割り当ての marker を消す。
pub(super) fn remove_lane_unassigned_marker(
    bindings: &mut Vec<BindingConfigEntry>,
    lane: LaneConfig,
    device: &str,
) {
    bindings.retain(|entry| {
        !(entry.device.eq_ignore_ascii_case(device)
            && entry.lane == Some(lane)
            && entry.control.is_empty())
    });
}

/// そのデバイスに直接書いた明示的な未割り当ての marker があるか。
pub(super) fn has_lane_unassigned_marker(
    bindings: &[BindingConfigEntry],
    lane: LaneConfig,
    device: &str,
) -> bool {
    bindings.iter().any(|entry| {
        entry.device.eq_ignore_ascii_case(device)
            && entry.lane == Some(lane)
            && entry.control.is_empty()
    })
}

pub(super) fn remove_lane_device_bindings(
    bindings: &mut Vec<BindingConfigEntry>,
    lane: LaneConfig,
    device: &str,
) {
    bindings.retain(|entry| !(device_matches(&entry.device, device) && entry.lane == Some(lane)));
}

/// そのスロットのデバイスに直接書かれた割り当て。1P / 2P は共通設定を含めない。
/// 明示的な未割り当ての marker (`control = ""`) は含めない。
pub(super) fn action_controls_for_slot(
    input: &ProfileInputConfig,
    action: InputActionConfig,
    slot: KeyBindingSlot,
) -> Vec<String> {
    action_buttons_for_row(input, action, slot.device())
        .into_iter()
        .map(|(_, control)| control)
        .collect()
}

/// The (device, control) buttons of an action on one controller row. The shared row
/// (`gamepad`) also holds the buttons tied to one controller (`gamepad:<id>`).
pub(super) fn action_buttons_for_row(
    input: &ProfileInputConfig,
    action: InputActionConfig,
    group: &str,
) -> Vec<(String, String)> {
    input
        .ui
        .bindings
        .iter()
        .filter(|entry| {
            in_controller_group(&entry.device, group)
                && entry.action == Some(action)
                && !entry.control.is_empty()
        })
        .map(|entry| (entry.device.clone(), entry.control.clone()))
        .collect()
}

/// The number shown for a controller a button is tied to: the place of its stable id among
/// all the controllers the profile's bindings name, in id order, from 1.
pub fn controller_number(input: &ProfileInputConfig, stable_id: &str) -> Option<usize> {
    let mut ids: Vec<&str> = input
        .ui
        .bindings
        .iter()
        .chain(input.play.values().flat_map(|mode| mode.bindings.iter()))
        .filter(|entry| crate::input::gamepad::side_gamepad_player(&entry.device).is_none())
        .filter_map(|entry| crate::input::gamepad::named_gamepad_stable_id(&entry.device))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids.iter().position(|id| *id == stable_id).map(|index| index + 1)
}

/// `control`, with the side of its controller (1P, 2P) when the device names one, else
/// the number of that controller.
pub fn label_with_controller(input: &ProfileInputConfig, device: &str, control: &str) -> String {
    if let Some(player) = crate::input::gamepad::side_gamepad_player(device) {
        return format!("{control} @ {player}P");
    }
    let Some(stable_id) = crate::input::gamepad::named_gamepad_stable_id(device) else {
        return control.to_string();
    };
    if let Some(player) = crate::input::gamepad::player_for_stable_id(stable_id) {
        return format!("{control} @ {player}P");
    }
    match controller_number(input, stable_id) {
        Some(number) => format!("{control} @ PAD {number}"),
        None => control.to_string(),
    }
}

/// コントローラー側のアクション割り当て状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionControllerBinding {
    /// 共通設定 (`gamepad`) を継承する。
    Inherit(Vec<String>),
    /// このスロットで割り当てたボタン。
    Explicit(Vec<String>),
    /// このスロットで明示的に割り当てを外した。
    Unassigned,
}

/// 1P / 2P のコントローラー割り当てを、継承・明示割り当て・明示的な未割り当てに分けて読む。
pub fn action_controller_binding(
    input: &ProfileInputConfig,
    action: InputActionConfig,
    slot: KeyBindingSlot,
) -> ActionControllerBinding {
    if slot == KeyBindingSlot::Midi {
        return ActionControllerBinding::Explicit(action_controls_for_slot(input, action, slot));
    }
    let common = action_controls_for_slot(input, action, KeyBindingSlot::Controller);
    if slot == KeyBindingSlot::Controller {
        return ActionControllerBinding::Explicit(common);
    }
    let device = slot.device();
    let has_override = input
        .ui
        .bindings
        .iter()
        .any(|entry| entry.device.eq_ignore_ascii_case(device) && entry.action == Some(action));
    if !has_override {
        return ActionControllerBinding::Inherit(common);
    }
    let controls = action_controls_for_slot(input, action, slot);
    if controls.is_empty() {
        ActionControllerBinding::Unassigned
    } else {
        ActionControllerBinding::Explicit(controls)
    }
}

pub(super) fn remove_action_exact_device_bindings(
    input: &mut ProfileInputConfig,
    action: InputActionConfig,
    device: &str,
) {
    input.ui.bindings.retain(|entry| {
        !(entry.device.eq_ignore_ascii_case(device) && entry.action == Some(action))
    });
}

pub(super) fn is_side_specific_gamepad_device(device: &str) -> bool {
    crate::config::play_input::gamepad_player_index(device).is_some()
}

pub(super) fn remove_action_device_bindings(
    input: &mut ProfileInputConfig,
    action: InputActionConfig,
    device: &str,
) {
    input
        .ui
        .bindings
        .retain(|entry| !(device_matches(&entry.device, device) && entry.action == Some(action)));
}

pub(super) fn device_matches(entry_device: &str, requested_device: &str) -> bool {
    if requested_device == "gamepad" {
        is_gamepad_device(entry_device)
    } else {
        entry_device == requested_device
    }
}

/// 表示・読取用。番号付きスロットは exact match を優先し、無ければ wildcard をフォールバック。
pub(super) fn device_matches_for_read(entry_device: &str, requested_device: &str) -> bool {
    if requested_device == "gamepad" {
        is_gamepad_device(entry_device)
    } else if is_gamepad_device(requested_device) {
        entry_device == requested_device || entry_device.eq_ignore_ascii_case("gamepad")
    } else {
        entry_device == requested_device
    }
}

/// One controller button of a lane in the order it is stored. The nth of a scratch direction (or
/// the nth of a key lane) is what the CONTROLLER, CONTROLLER 2 and CONTROLLER 3 rows show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LaneButton {
    pub(super) device: String,
    pub(super) control: String,
    /// The rotation direction of a scratch lane, `None` on a key lane.
    pub(super) direction: Option<ScratchDirectionConfig>,
}

/// Whether an entry's device belongs to the controller row `group`. The shared row (`gamepad`)
/// also holds the buttons that name one controller (`gamepad:<id>`).
pub(super) fn in_controller_group(entry_device: &str, group: &str) -> bool {
    if group.eq_ignore_ascii_case("gamepad") {
        entry_device.eq_ignore_ascii_case("gamepad")
            || crate::input::gamepad::named_gamepad_stable_id(entry_device).is_some()
    } else {
        entry_device.eq_ignore_ascii_case(group)
    }
}

pub(super) fn lane_controller_entries<'a>(
    bindings: &'a [BindingConfigEntry],
    lane: LaneConfig,
    group: &'a str,
) -> impl Iterator<Item = &'a BindingConfigEntry> + 'a {
    bindings.iter().filter(move |entry| {
        entry.lane == Some(lane)
            && entry.action.is_none()
            && in_controller_group(&entry.device, group)
    })
}

/// The buttons a lane has on the controller row `group` (`gamepad`, `gamepad1`, `gamepad2`), in
/// order. A side row with no buttons of its own shows the shared ones, as the play input does.
/// On a scratch lane every button has a direction: a button with none is read from its name, and a
/// legacy one that fits neither stands for both directions.
pub(super) fn read_lane_buttons(
    bindings: &[BindingConfigEntry],
    lane: LaneConfig,
    group: &str,
) -> Vec<LaneButton> {
    let mut entries: Vec<&BindingConfigEntry> = lane_controller_entries(bindings, lane, group)
        .filter(|entry| !entry.control.is_empty())
        .collect();
    let mut rewrite_wildcard = false;
    if entries.is_empty() && is_side_specific_gamepad_device(group) {
        entries = lane_controller_entries(bindings, lane, "gamepad")
            .filter(|entry| !entry.control.is_empty())
            .collect();
        rewrite_wildcard = true;
    }
    let scratch_lane = is_scratch_lane(lane);
    let mut buttons: Vec<LaneButton> = Vec::new();
    let explicit = |direction| {
        entries.iter().any(|entry| {
            entry.scratch == Some(direction)
                || (entry.scratch.is_none()
                    && match direction {
                        ScratchDirectionConfig::Up => is_scratch_up_control(&entry.control),
                        ScratchDirectionConfig::Down => is_scratch_down_control(&entry.control),
                    })
        })
    };
    let (explicit_up, explicit_down) =
        (explicit(ScratchDirectionConfig::Up), explicit(ScratchDirectionConfig::Down));
    let mut expanded_undirected = false;
    for entry in entries.iter() {
        let device = if rewrite_wildcard && entry.device.eq_ignore_ascii_case("gamepad") {
            group.to_string()
        } else {
            entry.device.clone()
        };
        let control = entry.control.clone();
        if !scratch_lane {
            buttons.push(LaneButton { device, control, direction: None });
            continue;
        }
        let direction = entry.scratch.or_else(|| {
            if is_scratch_up_control(&control) {
                Some(ScratchDirectionConfig::Up)
            } else if is_scratch_down_control(&control) {
                Some(ScratchDirectionConfig::Down)
            } else {
                None
            }
        });
        match direction {
            Some(direction) => {
                buttons.push(LaneButton { device, control, direction: Some(direction) })
            }
            // The first legacy button without a direction stands for the directions that have none.
            None if !expanded_undirected => {
                expanded_undirected = true;
                if !explicit_up {
                    buttons.push(LaneButton {
                        device: device.clone(),
                        control: control.clone(),
                        direction: Some(ScratchDirectionConfig::Up),
                    });
                }
                if !explicit_down {
                    buttons.push(LaneButton {
                        device,
                        control,
                        direction: Some(ScratchDirectionConfig::Down),
                    });
                }
            }
            None => {}
        }
    }
    buttons
}

/// The position in `buttons` of the `ordinal`th button of `direction`.
pub(super) fn nth_lane_button(
    buttons: &[LaneButton],
    direction: Option<ScratchDirectionConfig>,
    ordinal: usize,
) -> Option<usize> {
    buttons
        .iter()
        .enumerate()
        .filter(|(_, button)| button.direction == direction)
        .nth(ordinal)
        .map(|(index, _)| index)
}

/// The control of the `ordinal`th button of a lane (and scratch direction) on a controller row.
pub(super) fn lane_button_control(
    bindings: &[BindingConfigEntry],
    lane: LaneConfig,
    group: &str,
    direction: Option<ScratchDirectionConfig>,
    ordinal: usize,
) -> Option<LaneButton> {
    let buttons = read_lane_buttons(bindings, lane, group);
    nth_lane_button(&buttons, direction, ordinal).map(|index| buttons[index].clone())
}

pub(super) fn scratch_direction_config(direction: ScratchDirection) -> ScratchDirectionConfig {
    match direction {
        ScratchDirection::Up => ScratchDirectionConfig::Up,
        ScratchDirection::Down => ScratchDirectionConfig::Down,
    }
}
