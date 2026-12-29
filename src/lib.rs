//! Rustmotes: a Horizon mod that supports Emotecraft. It plays Emotecraft's emotes, and speaks to
//! servers that have Emotecraft's plugin or mod, so Horizon and Java players see each other's.
pub mod anim;
mod game;
pub mod json;
mod library;
pub mod png;
pub mod proto;
pub mod wire;

#[cfg(test)]
mod packet_tests;
#[cfg(test)]
mod reference_tests;

use game::Game;
use mod_api::*;
use std::sync::{Mutex, MutexGuard};

const ID: &str = "rustmotes";

#[derive(Default)]
struct Rustmotes(Mutex<Game>);

impl Rustmotes {
    fn game(&self) -> MutexGuard<'_, Game> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[mod_api::horizon_mod]
impl Hooks for Rustmotes {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        for (id, key, label) in [
            ("wheel", "key.keyboard.b", "key.emotecraft.fastchoose"),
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
        ] {
            let key = setting.key.clone();
            if let Err(e) = r.register_setting(setting) {
                eprintln!("[rustmotes] {key}: {e}");
            } else if let Err(e) = r.categorize_setting(&key, &label(&format!("category.{category}"))) {
                eprintln!("[rustmotes] {key}: {e}");
            }
        }
    }

    fn client_player_logging_in(&self, _: &mut dyn ClientHost, event: &mut ClientPlayerLoggingInEvent) {
        self.game().joined(event.uuid);
    }

    fn client_player_logging_out(&self, _: &mut dyn ClientHost, _: &mut ClientPlayerLoggingOutEvent) {
        self.game().left();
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
    }

    fn set_player_pose(&self, _: &dyn ClientHost, event: &mut SetPlayerPoseEvent<'_>) {
        self.game().pose(event.player_ref.uuid(), event.player.partial, event.pose);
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
