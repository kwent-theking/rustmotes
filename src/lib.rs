//! Rustmotes: a Horizon mod that supports Emotecraft. It plays Emotecraft's emotes, and speaks to
//! servers that have Emotecraft's plugin or mod, so Horizon and Java players see each other's.
pub mod anim;
mod figure;
mod game;
pub mod json;
pub mod jxl;
mod layer;
mod library;
pub mod model;
pub mod png;
pub mod proto;
pub mod song;
mod ui;
pub mod wire;

#[cfg(test)]
mod test_host {
    use mod_api::prelude::*;
    use mod_api::{CameraType, ClientHost, Host, SoundPlay, SoundRef};
    use std::cell::Cell;

    pub struct CameraHost(pub Cell<CameraType>);

    impl Host for CameraHost {}
    mod_api::impl_host_areas!(CameraHost);
    impl ClientHost for CameraHost {}
    mod_api::impl_client_host_areas!(CameraHost, except(client_view, config, client_input, effects));
    impl ConfigClientHost for CameraHost {
        fn translate(&self, _: &str) -> Option<String> { None }
        fn setting_choice(&self, _: &str) -> Option<u32> { None }
        fn setting_bool(&self, key: &str) -> Option<bool> { (key == "icons").then_some(true) }
    }
    impl ClientInputClientHost for CameraHost {
        fn millis(&self) -> u64 { 0 }
    }
    impl EffectsClientHost for CameraHost {
        fn play_local_sound(&self, _: &SoundPlay, _: u32) -> Option<SoundRef> { None }
    }
    impl ClientViewClientHost for CameraHost {
        fn camera_type(&self) -> CameraType { self.0.get() }
        fn set_camera_type(&self, camera: CameraType) { self.0.set(camera); }
    }
}

#[cfg(test)]
mod packet_tests;
#[cfg(test)]
mod reference_tests;

use game::Game;
use ui::{Page, Ui};
use mod_api::*;
use std::sync::{Arc, Mutex, MutexGuard};

const ID: &str = "rustmotes";

#[derive(Default)]
struct Rustmotes(Arc<Mutex<Game>>, Mutex<Ui>);

impl Rustmotes {
    fn game(&self) -> MutexGuard<'_, Game> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Hands an input to Rustmotes' own screen, if that is the one open.
    fn screen(&self, host: &dyn ClientHost, input: impl FnOnce(&mut Ui, &mut Game)) -> Flow {
        // The question about opening the website lies over the menu, which would show through and take its keys.
        if host.mod_screen() != Some(ID) || host.observed_screen_id().is_some_and(|s| s.id == "link_prompt") {
            return Flow::Continue;
        }
        // Match the game tick's game → UI lock order.
        let mut game = self.game();
        let mut ui = self.1.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        input(&mut ui, &mut game);
        Flow::Cancel
    }
}

/// The sound a button makes.
fn click(host: &dyn ClientHost) {
    host.play_local_sound(&SoundPlay::ui("minecraft:ui.button.click"), 0);
}

fn is_wheel_key(host: &dyn ClientHost, key: &str) -> bool {
    host.mod_key(ID, "wheel").is_some_and(|(k, _)| k == key)
}

/// Whether the wheel is open only while its key is held.
fn holds(host: &dyn ClientHost) -> bool {
    host.setting_choice("close_wheel") == Some(1)
}

#[mod_api::horizon_mod]
impl Hooks for Rustmotes {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        for (id, key, label) in [
            ("wheel", "key.keyboard.n", "key.emotecraft.fastchoose"),
            ("stop", "key.keyboard.unknown", "key.emotecraft.stop"),
        ] {
            r.register_key_mapping(
                KeyRegistration::new(id, key)
                    .label(label)
                    .category("key.category.emotecraft.keybinding")
                    .context(KeyConflictContext::InGame),
            );
        }
        let label = |key: &str| format!("emotecraft.otherconfig.{key}");
        let tip = |key: &str| format!("emotecraft.otherconfig.{key}.tooltip");
        for (category, setting) in [
            (
                "general",
                SettingSpec::choice(
                    "camera",
                    label("cameraType"),
                    ["rustmotes.camera.front", "rustmotes.camera.back", "rustmotes.camera.keep"],
                    0,
                ),
            ),
            (
                "general",
                SettingSpec::choice(
                    "close_wheel",
                    label("closeWheelType"),
                    ["rustmotes.close.press", "rustmotes.close.hold"],
                    0,
                )
                .tooltip(tip("closeWheelType")),
            ),
            ("general", SettingSpec::toggle("wheel_keys", label("enableWheelKeyboardNav"), true)),
            ("general", SettingSpec::toggle("join_message", "rustmotes.join_message", true)),
            ("general", SettingSpec::toggle("icons", label("showIconsIfPossible"), false)),
            ("general", SettingSpec::toggle("round_wheel", label("oldChooseWheel"), false)),
            ("expert", SettingSpec::toggle("check_pose", label("checkPose"), true).tooltip(tip("checkPose"))),
            (
                "expert",
                SettingSpec::range("stop_speed", label("stopthreshold"), 0.02, 1.0, 0.01, 0.04)
                    .tooltip(tip("stopthreshold")),
            ),
            ("expert", SettingSpec::toggle("normalize", label("normalizeSoundVolume"), true)),
            (
                "expert",
                SettingSpec::range("other_volume", label("otherEmoteVolume"), 0.0, 1.0, 0.05, 1.0)
                    .tooltip(tip("otherEmoteVolume")),
            ),
        ] {
            let key = setting.key.clone();
            if let Err(e) = r.register_setting(setting) {
                eprintln!("[rustmotes] {key}: {e}");
            } else if let Err(e) = r.categorize_setting(&key, &label(&format!("category.{category}"))) {
                eprintln!("[rustmotes] {key}: {e}");
            }
        }
    }

    fn register_entity_layers(&self, _: &RegistrationContext, event: &mut RegisterEntityLayersEvent<'_>) {
        for (model, slim) in [(PlayerModel::Wide, false), (PlayerModel::Slim, true)] {
            let target = LayerTarget::Player(model);
            let layer = layer::Layer { game: self.0.clone(), slim };
            if let Err(e) = event.layers.add_with_stock(target.clone(), Arc::new(layer)) {
                eprintln!("[rustmotes] emotes' models are not drawn: {e}");
                continue;
            }
            // The layer draws them itself, moved by an emote or as the game would.
            for hand in Hand::BOTH {
                if let Err(e) = event.layers.hide(target.clone(), StockLayer::HeldItem(hand)) {
                    eprintln!("[rustmotes] emotes do not move items: {e}");
                }
            }
        }
    }

    fn client_resources_reloaded(&self, _: &mut dyn ClientHost, _: &mut ClientResourcesReloadedEvent) {
        self.game().reload();
    }

    fn client_player_logging_in(&self, host: &mut dyn ClientHost, event: &mut ClientPlayerLoggingInEvent) {
        let mut game = self.game();
        if self.1.lock().unwrap_or_else(std::sync::PoisonError::into_inner).world_left() {
            game.library.save(host);
        }
        game.joined(host, event.uuid);
    }

    fn client_player_logging_out(&self, host: &mut dyn ClientHost, _: &mut ClientPlayerLoggingOutEvent) {
        let mut game = self.game();
        if self.1.lock().unwrap_or_else(std::sync::PoisonError::into_inner).world_left() {
            game.library.save(host);
        }
        game.left(host);
    }

    fn client_entity_leave(&self, _: &mut dyn ClientHost, event: &mut ClientEntityLeaveEvent<'_>) {
        self.game().unseen(event.uuid.0, event.entity);
    }

    fn client_packet(&self, host: &mut dyn ClientHost, event: &mut ClientPacketEvent<'_>) {
        if let Some(p) = event.packet.custom_payload.as_ref().filter(|p| p.channel == proto::CHANNEL) {
            self.game().received(host, &p.data);
        }
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        let mut game = self.game();
        game.library.tick(host);
        game.tick(host);
        if host.consume_click(ID, "stop") {
            game.stop(host);
        }
        let mut ui = self.1.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if host.consume_click(ID, "wheel") && host.mod_screen_open(ID) {
            ui.open(host, Page::Wheel);
        }
        for todo in std::mem::take(&mut ui.todo) {
            ui::run(todo, host, &mut game);
        }
    }

    fn input_key(&self, host: &mut dyn ClientHost, event: &mut InputKeyEvent<'_>) {
        if event.action == KeyAction::Press && host.playing() {
            let mut game = self.game();
            let id = game.library.keys.iter().find(|(k, _)| k == event.key).map(|(_, id)| *id);
            if let Some(emote) = id.and_then(|id| game.library.get(id)).map(|e| e.emote.clone()) {
                // Emotecraft says nothing either when the player is moving.
                let _ = game.play(host, &emote);
            }
        }
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        let mouse = event.screen.mouse;
        self.screen(host, |ui, game| ui.draw(&mut *event.draw, host, mouse, game));
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        let (at, button, modifiers) = (event.screen.mouse, event.button, event.modifiers);
        self.screen(host, |ui, game| ui.mouse_pressed(host, &mut game.library, at, button, modifiers))
    }

    fn screen_mouse_button_released_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonReleasedPreEvent<'_>,
    ) -> Flow {
        let button = event.button;
        self.screen(host, |ui, _| ui.mouse_released(button))
    }

    fn screen_mouse_dragged_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseDraggedPreEvent<'_>) -> Flow {
        let (at, button) = (event.screen.mouse, event.button);
        self.screen(host, |ui, _| ui.mouse_dragged(host, at, button))
    }

    fn screen_mouse_scrolled_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseScrolledPreEvent<'_>) -> Flow {
        let (at, by) = (event.screen.mouse, event.scroll[1]);
        self.screen(host, |ui, _| ui.scrolled(at, by))
    }

    fn screen_key_pressed_pre(&self, host: &dyn ClientHost, event: &mut ScreenKeyPressedPreEvent<'_>) -> Flow {
        let (key, modifiers, repeat) = (event.key, event.modifiers, event.repeat);
        self.screen(host, |ui, game| {
            // The key that opened the wheel still repeats while it is held.
            if !(repeat && is_wheel_key(host, key)) {
                ui.key_pressed(host, &mut game.library, key, modifiers);
            }
        })
    }

    fn screen_key_released_pre(&self, host: &dyn ClientHost, event: &mut ScreenKeyReleasedPreEvent<'_>) -> Flow {
        let (key, at) = (event.key, event.screen.mouse);
        self.screen(host, |ui, game| ui.key_released(host, &game.library, key, at))
    }

    fn screen_char_typed_pre(&self, host: &dyn ClientHost, event: &mut ScreenCharTypedPreEvent<'_>) -> Flow {
        let c = event.c;
        self.screen(host, |ui, _| ui.typed(host, c))
    }

    fn set_player_pose(&self, host: &dyn ClientHost, event: &mut SetPlayerPoseEvent<'_>) {
        let entity = event.player_ref.entity();
        let mut game = self.game();
        game.seen(event.player_ref.uuid(), entity);
        game.pose(host, event.player_ref.uuid(), event.player.id, event.player.partial, event.pose);
    }

    fn register_client_commands(&self, _: &mut dyn ClientHost, event: &mut RegisterClientCommandsEvent<'_>) {
        event.commands.push(Command::new("emotes-client play <emote:text>"));
        event.commands.push(Command::new("emotes-client stop"));
    }

    fn command(&self, host: &mut dyn ClientHost, event: &mut CommandEvent<'_>) -> Flow {
        let Some(rest) = event.command.strip_prefix("emotes-client") else { return Flow::Continue };
        let mut game = self.game();
        let answer = if rest.trim() == "stop" {
            game.stop(host);
            None
        } else if let Some(name) = rest.trim().strip_prefix("play ") {
            match game.library.named(name.trim().trim_matches('"')).map(|e| e.emote.clone()) {
                Some(emote) => {
                    let _ = game.play(host, &emote);
                    None
                }
                None => {
                    let names: Vec<_> = game.library.entries.iter().map(|e| e.emote.name.as_str()).collect();
                    Some(Text::translate("rustmotes.command.unknown", vec![Text::literal(names.join(", "))]))
                }
            }
        } else {
            return Flow::Continue;
        };
        if let Some(Err(e)) = answer.map(|a| host.chat_line(a)) {
            eprintln!("[rustmotes] {e:?}");
        }
        Flow::Cancel
    }
}
