mod history;
mod net;
mod platform;
mod ui;

use bevy::{prelude::*, window::WindowResolution};
use duet_protocol::{GameSettings, Profile};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    players: [Profile; 2],
    dark: bool,
    #[serde(flatten)]
    settings: GameSettings,
    remote: String,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            players: [Profile::new("", 0), Profile::new("", 1)],
            dark: false,
            settings: GameSettings::default(),
            remote: option_env!("DUET_REMOTE_ORIGIN").unwrap_or_default().into(),
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), bevy_main)]
pub fn main() {
    let mut window = Window {
        title: "Игры на двоих".into(),
        resolution: WindowResolution::new(430, 800),
        ..default()
    };
    #[cfg(target_arch = "wasm32")]
    {
        window.canvas = Some("#duet".into());
        window.fit_canvas_to_parent = true;
        window.prevent_default_event_handling = true;
    }
    #[cfg(target_os = "ios")]
    {
        use bevy::window::{MonitorSelection, WindowMode};
        // This leaves Winit's UIKit window size unset so UIKit supplies the
        // bounds and can resize the render surface in an iPad window.
        window.mode = WindowMode::BorderlessFullscreen(MonitorSelection::Primary);
    }
    #[cfg(target_os = "android")]
    {
        window.resizable = false;
    }
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios", target_os = "android")))]
    let _ = &mut window;
    let plugins = DefaultPlugins.set(WindowPlugin {
        primary_window: Some(window),
        ..default()
    });
    #[cfg(target_os = "android")]
    let plugins = {
        use bevy::render::{
            RenderPlugin,
            settings::{
                RenderCreation, WgpuFeatures, WgpuLimits, WgpuSettings, WgpuSettingsPriority,
            },
        };

        // This 2D UI needs no compute shaders. The Android compatibility
        // limits also avoid a MediaTek shader-compiler abort at startup.
        plugins.set(RenderPlugin {
            render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
                priority: WgpuSettingsPriority::WebGL2,
                limits: WgpuLimits {
                    max_texture_dimension_2d: 4096,
                    ..WgpuLimits::downlevel_webgl2_defaults()
                },
                features: WgpuFeatures::empty(),
                ..default()
            })),
            ..default()
        })
    };
    App::new()
        .insert_resource(ClearColor(Color::srgb_u8(247, 245, 240)))
        .add_plugins(plugins)
        .add_plugins(ui::GameUi)
        .run();
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn boot() {
    platform::watch_invitations();
    main();
}

#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
pub extern "C" fn duet_main() {
    main();
}
