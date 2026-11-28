use crate::{Preferences, history::History, net, platform};
use bevy::{
    asset::RenderAssetUsages,
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput},
        mouse::MouseWheel,
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    text::FontSize,
    window::{AppLifecycle, PrimaryWindow},
};
use duet_protocol::*;
use duet_rules::{GameRules, WordGame};
use web_time::Instant;

const INK: Color = Color::srgb_u8(31, 34, 50);
const MUTED: Color = Color::srgb_u8(88, 89, 105);
const PAPER: Color = Color::srgb_u8(247, 245, 240);
const LINE: Color = Color::srgb_u8(225, 224, 232);
const CARD: Color = Color::srgb_u8(36, 40, 76);
const ACCENT: Color = Color::srgb_u8(76, 58, 172);
const MINT: Color = Color::srgb_u8(203, 251, 206);
const WHITE: Color = Color::WHITE;
const CORAL: Color = Color::srgb_u8(255, 217, 211);
const AVATARS: [Color; 8] = [
    Color::srgb_u8(225, 222, 253),
    MINT,
    CORAL,
    Color::srgb_u8(255, 224, 159),
    Color::srgb_u8(196, 235, 250),
    Color::srgb_u8(249, 212, 239),
    Color::srgb_u8(211, 223, 247),
    Color::srgb_u8(222, 234, 187),
];

pub struct GameUi;

impl Plugin for GameUi {
    fn build(&self, app: &mut App) {
        app.init_resource::<State>()
            .add_systems(Startup, setup)
            .add_systems(
                Update,
                (input, keyboard, poll, layout, rebuild, timer).chain(),
            )
            .add_systems(Update, scroll);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Home,
    Setup,
    Profiles,
    History,
    Join,
    Remote,
    Opening,
    Game,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Profile,
    Invite,
    Remote,
}

#[derive(Clone, Copy, Component)]
enum Click {
    Page(Page),
    Difficulty(Difficulty),
    Format(Format),
    RoundSize(u8),
    HistoryPage(usize),
    Shared,
    Lan,
    Join,
    Remote,
    Voice,
    Mute,
    Copy,
    Scan,
    Pick(usize),
    Avatar(u8),
    NextAvatar,
    Edit(Field),
    Submit,
    Cancel,
    Match(Action),
    Back,
}

#[derive(Component)]
struct Scroller;
#[derive(Component)]
struct Content;
#[derive(Component)]
struct TimeText;
#[derive(Resource)]
struct UiFont(Handle<Font>);

#[derive(Resource)]
struct State {
    page: Page,
    prefs: Preferences,
    history: History,
    history_page: usize,
    selected: usize,
    join: String,
    edit: Option<Field>,
    text: String,
    inline_edit: bool,
    dirty: bool,
    wide: bool,
    msg: String,
    origin: Instant,
    epoch_ms: u64,
    displayed_at: Instant,
    rtt: u64,
    local: Option<WordGame>,
    connection: Option<net::Handle>,
    view: Option<Box<Snapshot>>,
    command: u64,
    offline: bool,
    invite: Option<String>,
    qr: Option<Handle<Image>>,
    muted: bool,
    browser: bool,
    network_action: Option<Click>,
    network_return: Page,
}

impl Default for State {
    fn default() -> Self {
        let invite = platform::invite();
        Self {
            page: if invite.is_some() {
                Page::Join
            } else {
                Page::Home
            },
            prefs: platform::load(),
            history: platform::load_history(),
            history_page: 0,
            selected: 0,
            join: invite.unwrap_or_default(),
            edit: None,
            text: String::new(),
            inline_edit: false,
            dirty: true,
            wide: false,
            msg: String::new(),
            origin: Instant::now(),
            epoch_ms: platform::unix_ms(),
            displayed_at: Instant::now(),
            rtt: 0,
            local: None,
            connection: None,
            view: None,
            command: platform::seed() % 1_000_000,
            offline: false,
            invite: None,
            qr: None,
            muted: false,
            browser: cfg!(target_arch = "wasm32"),
            network_action: None,
            network_return: Page::Setup,
        }
    }
}

impl State {
    fn now(&self) -> u64 {
        self.epoch_ms + self.origin.elapsed().as_millis() as u64
    }

    fn reset(&mut self, page: Page) {
        if let Some(connection) = self.connection.take() {
            let _ = connection.input.try_send(net::Input::Leave);
        }
        self.local = None;
        self.view = None;
        self.invite = None;
        self.qr = None;
        self.muted = false;
        self.rtt = 0;
        self.offline = false;
        self.edit = None;
        self.msg.clear();
        self.page = page;
        if page == Page::Join {
            self.selected = 0;
        }
        self.dirty = true;
    }

    fn persist(&mut self) {
        if let Err(error) = platform::save(&self.prefs) {
            self.msg = format!("Не удалось сохранить профиль. {error}");
        }
        self.dirty = true;
    }

    fn local_view(&mut self) {
        if let Some(game) = &self.local {
            let now = self.now();
            let public = game.view(Seat::Host, now);
            let snapshot = game.view(public.active, now);
            self.set_view(Box::new(snapshot));
        }
    }

    fn record_history(&mut self, snapshot: &Snapshot) {
        if self.history.record(snapshot)
            && let Err(error) = platform::save_history(&self.history)
        {
            self.msg = format!("Не удалось сохранить историю. {error}");
            self.dirty = true;
        }
    }

    fn leave_match(&mut self) {
        let Some(mut snapshot) = self.view.clone() else {
            return;
        };
        if matches!(
            snapshot.phase,
            Phase::Ready | Phase::Playing | Phase::Paused
        ) {
            snapshot.phase = Phase::Interrupted;
            self.record_history(&snapshot);
        }
    }

    fn set_view(&mut self, snapshot: Box<Snapshot>) {
        self.record_history(&snapshot);
        if snapshot.external_votes == [true; 2]
            && self
                .view
                .as_ref()
                .is_none_or(|old| old.external_votes != [true; 2])
            && let Some(connection) = &self.connection
        {
            let _ = connection.input.try_send(net::Input::VoiceStop);
        }
        if self
            .view
            .as_ref()
            .is_none_or(|old| old.revision != snapshot.revision)
            || self.offline
            || self.page != Page::Game
        {
            self.dirty = true;
        }
        self.offline = false;
        self.displayed_at = Instant::now();
        self.view = Some(snapshot);
        self.page = Page::Game;
    }

    fn command(&mut self, action: Action) {
        let Some(snapshot) = &self.view else { return };
        if self.offline {
            return;
        }
        self.command += 1;
        let command = duet_protocol::Command {
            id: self.command,
            match_id: snapshot.match_id,
            turn: snapshot.turn,
            round: snapshot.round,
            action,
        };
        let seat = if matches!(action, Action::StartMatch | Action::Rematch) && self.local.is_some()
        {
            Seat::Host
        } else {
            snapshot.seat
        };
        let now = self.now();
        if let Some(game) = &mut self.local {
            game.command(seat, command, now);
            self.local_view();
        } else if let Some(connection) = &self.connection {
            let _ = connection.input.try_send(net::Input::Command(command));
        }
    }

    fn select(&mut self, action: Click) {
        self.dirty = true;
        self.msg.clear();
        match action {
            Click::Page(page) => {
                self.page = page;
                if page == Page::History {
                    self.history_page = 0;
                }
                if page == Page::Join {
                    self.selected = 0;
                }
                self.edit = None;
            }
            Click::Back => {
                let finished = self
                    .view
                    .as_ref()
                    .is_some_and(|view| view.phase == Phase::Finished);
                let previous_error = self.msg.clone();
                self.leave_match();
                let history_error =
                    (self.msg != previous_error).then(|| std::mem::take(&mut self.msg));
                let page = if finished {
                    Page::Home
                } else if self.connection.is_some() {
                    self.network_return
                } else {
                    Page::Setup
                };
                self.reset(page);
                if let Some(error) = history_error {
                    self.msg = error;
                }
            }
            Click::Difficulty(difficulty) => {
                self.change_settings(|settings| settings.difficulty = difficulty)
            }
            Click::Format(format) => self.change_settings(|settings| settings.format = format),
            Click::RoundSize(size) => {
                self.change_settings(|settings| settings.set_round_size(size))
            }
            Click::HistoryPage(index) => self.history_page = index,
            Click::Shared => {
                self.reset(Page::Game);
                let mut game = WordGame::new(Mode::Shared, self.prefs.settings, platform::seed())
                    .with_identity(format!("local-{:016x}", platform::seed()));
                let now = self.now();
                for seat in Seat::ALL {
                    game.set_player(seat, self.prefs.players[seat.index()].clone(), now);
                }
                self.local = Some(game);
                self.local_view();
                self.command(Action::StartMatch);
            }
            Click::Lan => {
                self.network_action = Some(action);
                platform::network();
            }
            Click::Join => {
                if InviteLink::parse(&self.join).is_none() {
                    self.msg = "Вставьте ссылку из комнаты ведущего".into();
                } else if self.join.starts_with("http://") && !self.browser {
                    self.network_action = Some(action);
                    platform::network();
                } else {
                    self.open_network(action);
                }
            }
            Click::Remote => {
                if !self.browser && url::Url::parse(&self.prefs.remote).is_err() {
                    self.msg = "Укажите HTTPS-адрес сервера комнаты".into();
                } else {
                    self.open_network(action);
                }
            }
            Click::Voice => platform::microphone(),
            Click::Mute => {
                if let Some(connection) = &self.connection {
                    self.muted = !self.muted;
                    let _ = connection.input.try_send(net::Input::Mute(self.muted));
                }
            }
            Click::Match(action) => self.command(action),
            Click::Copy => {
                if let Some(invite) = &self.invite {
                    #[cfg(target_arch = "wasm32")]
                    platform::copy(invite);
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        self.msg = if platform::copy(invite) {
                            "Ссылка скопирована"
                        } else {
                            "Откройте QR другим устройством"
                        }
                        .into();
                    }
                }
            }
            Click::Scan => {
                self.edit = Some(Field::Invite);
                self.inline_edit = false;
                if !platform::scan() {
                    self.edit = None;
                    self.begin_edit(Field::Invite);
                }
            }
            Click::Pick(index) => self.selected = index,
            Click::Avatar(avatar) => {
                self.prefs.players[self.selected].avatar = avatar;
                self.persist();
            }
            Click::NextAvatar => {
                self.prefs.players[0].avatar = (self.prefs.players[0].avatar + 1) % 8;
                self.persist();
            }
            Click::Edit(field) => self.begin_edit(field),
            Click::Submit => self.finish_edit(Some(self.text.clone())),
            Click::Cancel => self.finish_edit(None),
        }
    }

    fn change_settings(&mut self, change: impl FnOnce(&mut GameSettings)) {
        let mut settings = self
            .view
            .as_ref()
            .map_or(self.prefs.settings, |view| view.settings);
        change(&mut settings);
        self.prefs.settings = settings;
        self.persist();
        if self.view.is_some() {
            self.command(Action::SetSettings(settings));
        }
    }

    fn begin_edit(&mut self, field: Field) {
        self.edit = Some(field);
        self.text = match field {
            Field::Profile => self.prefs.players[self.selected].name.clone(),
            Field::Invite => self.join.clone(),
            Field::Remote => self.prefs.remote.clone(),
        };
        let title = match field {
            Field::Profile => "Имя игрока",
            Field::Invite => "Ссылка на комнату",
            Field::Remote => "Адрес сервера",
        };
        self.inline_edit = !platform::prompt(title, &self.text);
    }

    fn finish_edit(&mut self, result: Option<String>) {
        let field = self.edit.take();
        self.inline_edit = false;
        self.dirty = true;
        let Some(value) = result else { return };
        match field {
            Some(Field::Profile) => {
                let slot = &mut self.prefs.players[self.selected];
                *slot = Profile::new(&value, slot.avatar);
                self.persist();
            }
            Some(Field::Invite) => self.join = value.trim().to_owned(),
            Some(Field::Remote) => {
                self.prefs.remote = value.trim().to_owned();
                self.persist();
            }
            None => {}
        }
    }

    fn open_network(&mut self, action: Click) {
        let join = self.join.clone();
        let prefs = self.prefs.clone();
        self.network_return = self.page;
        self.reset(Page::Opening);
        self.connection = match action {
            Click::Join => Some(net::connect(join, prefs.players[0].clone())),
            #[cfg(not(target_arch = "wasm32"))]
            Click::Lan => Some(net::create_lan(prefs.settings, prefs.players[0].clone())),
            #[cfg(not(target_arch = "wasm32"))]
            Click::Remote => Some(net::create_remote(
                prefs.remote,
                prefs.settings,
                prefs.players[0].clone(),
            )),
            #[cfg(target_arch = "wasm32")]
            Click::Remote => Some(net::create_remote(prefs.settings, prefs.players[0].clone())),
            _ => None,
        };
    }

    fn seconds(&self) -> u64 {
        self.view.as_ref().map_or(0, |view| {
            let elapsed = if view.phase == Phase::Playing {
                self.displayed_at.elapsed().as_millis() as u64 + self.rtt / 2
            } else {
                0
            };
            view.remaining_ms.saturating_sub(elapsed).div_ceil(1000)
        })
    }
}

fn setup(mut commands: Commands, mut fonts: ResMut<Assets<Font>>, mut state: ResMut<State>) {
    #[cfg(all(target_os = "ios", target_abi = "sim"))]
    if std::env::args().any(|arg| arg == "--qa-layout") {
        state.prefs.settings.format = Format::Rounds;
        state.select(Click::Shared);
        state.command(Action::StartTurn);
    }
    let _ = &mut state;
    let bytes = include_bytes!("../../../assets/NotoSans-Regular.ttf").to_vec();
    let font = fonts.add(Font::from_bytes(bytes));
    commands.insert_resource(UiFont(font));
    commands.spawn(Camera2d);
}

fn input(buttons: Query<(&Interaction, &Click), Changed<Interaction>>, mut state: ResMut<State>) {
    for (interaction, action) in &buttons {
        if *interaction == Interaction::Pressed {
            state.select(*action);
        }
    }
}

fn keyboard(
    mut keys: MessageReader<KeyboardInput>,
    held: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<State>,
) {
    for key in keys.read() {
        if !state.inline_edit || key.state != ButtonState::Pressed {
            continue;
        }
        let limit: usize = if state.edit == Some(Field::Profile) {
            24
        } else {
            1024
        };
        match key.logical_key {
            Key::Enter => state.select(Click::Submit),
            Key::Escape => state.select(Click::Cancel),
            Key::Backspace => {
                state.text.pop();
                state.dirty = true;
            }
            _ => {
                #[cfg(not(any(target_os = "android", target_os = "ios", target_arch = "wasm32")))]
                if key.key_code == KeyCode::KeyV
                    && (held.pressed(KeyCode::ControlLeft) || held.pressed(KeyCode::ControlRight))
                {
                    if let Ok(mut clipboard) = arboard::Clipboard::new()
                        && let Ok(value) = clipboard.get_text()
                    {
                        state.text = value
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(limit)
                            .collect();
                        state.dirty = true;
                    }
                    continue;
                }
                let _ = &held;
                if let Some(text) = &key.text {
                    let available = limit.saturating_sub(state.text.chars().count());
                    state
                        .text
                        .extend(text.chars().filter(|c| !c.is_control()).take(available));
                    state.dirty = true;
                }
            }
        }
    }
}

fn poll(
    mut state: ResMut<State>,
    mut images: ResMut<Assets<Image>>,
    mut lifecycle: MessageReader<AppLifecycle>,
) {
    for event in lifecycle.read() {
        if matches!(event, AppLifecycle::Suspended | AppLifecycle::WillSuspend) {
            let now = state.now();
            if let Some(game) = &mut state.local {
                game.tick(now);
                game.suspend(PauseReason::Background, now);
                state.local_view();
            }
        }
    }
    let now = state.now();
    if state.local.as_mut().is_some_and(|game| game.tick(now)) {
        state.local_view();
    }
    for event in platform::take_events() {
        match event {
            platform::Event::Text(result) => state.finish_edit(result),
            #[cfg(target_arch = "wasm32")]
            platform::Event::Invitation(url) => {
                state.reset(Page::Join);
                state.join = url;
            }
            #[cfg(target_arch = "wasm32")]
            platform::Event::Copied(copied) if state.invite.is_some() => {
                state.msg = if copied {
                    "Ссылка скопирована"
                } else {
                    "Откройте QR другим устройством"
                }
                .into();
                state.dirty = true;
            }
            #[cfg(target_arch = "wasm32")]
            platform::Event::Copied(_) => {}
            platform::Event::Microphone(true) => {
                if let (Some(connection), Some(view)) = (&state.connection, &state.view) {
                    let _ = connection.input.try_send(net::Input::VoiceStart(view.seat));
                    state.command(Action::Voice(VoiceState::Connecting));
                    state.muted = false;
                }
            }
            platform::Event::Microphone(false) => {
                state.msg = "Разрешите доступ к микрофону в настройках телефона".into();
                state.dirty = true;
            }
            platform::Event::Network(granted) => {
                if let Some(action) = state.network_action.take() {
                    if granted {
                        state.open_network(action);
                    } else {
                        state.msg =
                            "Разрешите доступ к локальной сети в настройках телефона".into();
                        state.dirty = true;
                    }
                }
            }
        }
    }
    loop {
        let Some(received) = state
            .connection
            .as_ref()
            .and_then(|connection| connection.events.try_recv().ok())
        else {
            break;
        };
        match received {
            net::Event::Invite(invite) => {
                if let Some(qr) = make_qr(&invite) {
                    state.qr = Some(images.add(qr));
                }
                state.invite = Some(invite);
                state.dirty = true;
            }
            net::Event::Snapshot(snapshot) => {
                if state.offline {
                    state.msg.clear();
                }
                state.set_view(snapshot);
            }
            net::Event::CommandFloor(id) => state.command = state.command.max(id),
            net::Event::Latency(ms) => {
                state.rtt = ms.min(1000);
            }
            net::Event::Voice(voice, notice) => {
                state.command(Action::Voice(voice));
                if let Some(notice) = notice {
                    state.msg = notice;
                    state.dirty = true;
                }
            }
            net::Event::Offline => {
                state.offline = true;
                if let Some(view) = &mut state.view {
                    view.word = None;
                }
                state.dirty = true;
            }
            net::Event::Closed(message) => {
                let next = state.network_return;
                state.reset(next);
                state.msg = message;
            }
        }
    }
}

fn make_qr(invite: &str) -> Option<Image> {
    let code = qrcode::QrCode::new(invite.as_bytes()).ok()?;
    let width = code.width();
    let size = width + 8;
    let mut pixels = vec![255; size * size * 4];
    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == qrcode::Color::Dark {
                let offset = ((y + 4) * size + x + 4) * 4;
                pixels[offset..offset + 3].fill(0);
            }
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: size as u32,
            height: size as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = bevy::image::ImageSampler::nearest();
    Some(image)
}

fn timer(state: Res<State>, timers: Query<&mut Text, With<TimeText>>) {
    for mut text in timers {
        let seconds = state.seconds().to_string();
        if text.0 != seconds {
            text.0 = seconds;
        }
    }
}

fn layout(window: Single<&Window, With<PrimaryWindow>>, mut state: ResMut<State>) {
    let wide = window.width() >= 680.0 && window.width() > window.height();
    if state.wide != wide {
        state.wide = wide;
        state.dirty = true;
    }
}

fn scroll(
    mut wheel: MessageReader<MouseWheel>,
    mut touches: MessageReader<TouchInput>,
    mut finger: Local<Option<(u64, f32)>>,
    scroller: Query<&mut ScrollPosition, With<Scroller>>,
) {
    let mut movement: f32 = wheel
        .read()
        .map(|event| {
            event.y
                * if event.unit == bevy::input::mouse::MouseScrollUnit::Line {
                    32.0
                } else {
                    1.0
                }
        })
        .sum();
    for touch in touches.read() {
        match touch.phase {
            TouchPhase::Started if finger.is_none() => *finger = Some((touch.id, touch.position.y)),
            TouchPhase::Moved => {
                if let Some((id, y)) = finger.as_mut()
                    && *id == touch.id
                {
                    movement += touch.position.y - *y;
                    *y = touch.position.y;
                }
            }
            TouchPhase::Ended | TouchPhase::Canceled
                if finger.is_some_and(|(id, _)| id == touch.id) =>
            {
                *finger = None
            }
            _ => {}
        }
    }
    if movement != 0.0 {
        for mut position in scroller {
            position.0.y = (position.0.y - movement).max(0.0);
        }
    }
}

fn rebuild(
    mut commands: Commands,
    mut state: ResMut<State>,
    font: Res<UiFont>,
    prior: Query<Entity, With<Content>>,
) {
    if !state.dirty {
        return;
    }
    state.dirty = false;
    for entity in prior {
        commands.entity(entity).despawn();
    }
    let font = &font.0;
    commands
        .spawn((
            Content,
            Scroller,
            BackgroundColor(PAPER),
            Node {
                width: percent(100),
                height: percent(100),
                justify_content: JustifyContent::Center,
                overflow: Overflow::scroll_y(),
                ..default()
            },
        ))
        .with_children(|parent| {
            parent
                .spawn(Node {
                    width: percent(100),
                    max_width: px(if state.wide { 930 } else { 620 }),
                    flex_direction: FlexDirection::Column,
                    flex_shrink: 0.0,
                    padding: UiRect {
                        left: px(if state.wide { 32 } else { 22 }),
                        right: px(if state.wide { 32 } else { 22 }),
                        top: px(if cfg!(target_os = "ios") { 46 } else { 29 }),
                        bottom: px(28),
                    },
                    row_gap: px(12),
                    ..default()
                })
                .with_children(|page| draw_page(page, font, &state));
        });
}

fn text(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    value: impl Into<String>,
    size: f32,
    color: Color,
) {
    parent.spawn((
        Text::new(value.into()),
        TextFont {
            font: font.clone().into(),
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(color),
    ));
}

fn button(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    label: &str,
    action: Click,
    primary: bool,
) {
    parent
        .spawn((
            Button,
            action,
            Node {
                min_height: px(49),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                padding: UiRect::axes(px(12), px(8)),
                border_radius: BorderRadius::all(px(15)),
                ..default()
            },
            BackgroundColor(if primary { ACCENT } else { LINE }),
        ))
        .with_children(|child| text(child, font, label, 19.0, if primary { WHITE } else { INK }));
}

fn row(parent: &mut ChildSpawnerCommands, build: impl FnOnce(&mut ChildSpawnerCommands)) {
    parent
        .spawn(Node {
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(9),
            row_gap: px(9),
            ..default()
        })
        .with_children(build);
}

fn panel(
    parent: &mut ChildSpawnerCommands,
    color: Color,
    build: impl FnOnce(&mut ChildSpawnerCommands),
) {
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(px(19)),
                row_gap: px(10),
                border_radius: BorderRadius::all(px(20)),
                ..default()
            },
            BackgroundColor(color),
        ))
        .with_children(build);
}

fn title(parent: &mut ChildSpawnerCommands, font: &Handle<Font>, title: &str) {
    text(parent, font, title, 34.0, INK);
}
fn body(parent: &mut ChildSpawnerCommands, font: &Handle<Font>, body: impl Into<String>) {
    text(parent, font, body, 17.0, MUTED);
}
fn profile_name(state: &State, player: usize) -> String {
    state.prefs.players[player]
        .clone()
        .for_seat(Seat::ALL[player])
        .name
}
fn name(snapshot: &Snapshot, seat: Seat) -> &str {
    snapshot.profiles[seat.index()]
        .as_ref()
        .map_or("Игрок", |profile| profile.name.as_str())
}

fn draw_page(parent: &mut ChildSpawnerCommands, font: &Handle<Font>, state: &State) {
    if state.inline_edit {
        title(
            parent,
            font,
            match state.edit {
                Some(Field::Profile) => "Имя игрока",
                Some(Field::Remote) => "Адрес сервера",
                _ => "Ссылка на комнату",
            },
        );
        panel(parent, WHITE, |child| {
            text(child, font, format!("{}▏", state.text), 21.0, INK)
        });
        body(parent, font, "Введите текст. Ctrl+V вставляет из буфера.");
        row(parent, |child| {
            button(child, font, "Сохранить", Click::Submit, true);
            button(child, font, "Отмена", Click::Cancel, false);
        });
        return;
    }
    match state.page {
        Page::Home => {
            title(parent, font, "Игры на двоих");
            panel(parent, CARD, |child| {
                text(child, font, "Угадай слово", 35.0, WHITE);
                text(child, font, "2 игрока · 2 режима", 18.0, MINT);
                text(
                    child,
                    font,
                    "Объясняйте слова по очереди или целыми раундами.",
                    19.0,
                    WHITE,
                );
            });
            button(parent, font, "Играть", Click::Page(Page::Setup), true);
            button(
                parent,
                font,
                "Присоединиться",
                Click::Page(Page::Join),
                false,
            );
            button(parent, font, "Профили", Click::Page(Page::Profiles), false);
            button(
                parent,
                font,
                "История игр",
                Click::Page(Page::History),
                false,
            );
        }
        Page::Setup => {
            title(parent, font, "Угадай слово");
            settings_controls(parent, font, state.prefs.settings);
            panel(parent, WHITE, |child| {
                body(
                    child,
                    font,
                    format!("{} и {}", profile_name(state, 0), profile_name(state, 1)),
                );
                button(
                    child,
                    font,
                    "Выбрать имена и аватары",
                    Click::Page(Page::Profiles),
                    false,
                );
            });
            if state.browser {
                button(parent, font, "Создать комнату", Click::Remote, true);
                button(parent, font, "Один экран", Click::Shared, false);
            } else {
                button(parent, font, "Один телефон", Click::Shared, true);
                button(parent, font, "Создать комнату рядом", Click::Lan, false);
                button(
                    parent,
                    font,
                    "Создать удалённую комнату",
                    Click::Page(Page::Remote),
                    false,
                );
            }
            button(
                parent,
                font,
                "Присоединиться",
                Click::Page(Page::Join),
                false,
            );
            button(parent, font, "К списку игр", Click::Page(Page::Home), false);
        }
        Page::Profiles => {
            title(parent, font, "Профили");
            row(parent, |child| {
                for index in 0..2 {
                    button(
                        child,
                        font,
                        &profile_name(state, index),
                        Click::Pick(index),
                        state.selected == index,
                    );
                }
            });
            button(
                parent,
                font,
                "Изменить имя",
                Click::Edit(Field::Profile),
                true,
            );
            body(parent, font, "Выберите аватар");
            row(parent, |child| {
                for (index, color) in AVATARS.into_iter().enumerate() {
                    let current = state.prefs.players[state.selected].avatar as usize == index;
                    child
                        .spawn((
                            Button,
                            Click::Avatar(index as u8),
                            Node {
                                width: px(51),
                                height: px(51),
                                border_radius: BorderRadius::all(px(25)),
                                border: UiRect::all(px(if current { 2 } else { 0 })),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(color),
                            BorderColor::all(ACCENT),
                        ))
                        .with_children(|child| {
                            text(child, font, (index + 1).to_string(), 19.0, INK)
                        });
                }
            });
            button(parent, font, "Готово", Click::Page(Page::Setup), false);
        }
        Page::History => draw_history(parent, font, state),
        Page::Join => {
            title(parent, font, "Войти в комнату");
            if !state.browser {
                button(parent, font, "Сканировать QR", Click::Scan, true);
            }
            if state.join.is_empty() {
                body(
                    parent,
                    font,
                    "Откройте ссылку ведущего или вставьте её сюда.",
                );
            } else {
                body(parent, font, "Приглашение готово");
            }
            if !state.browser || state.join.is_empty() {
                button(
                    parent,
                    font,
                    "Ввести ссылку",
                    Click::Edit(Field::Invite),
                    false,
                );
            }
            body(
                parent,
                font,
                format!("Имя в комнате · {}", profile_name(state, 0)),
            );
            button(
                parent,
                font,
                "Изменить имя",
                Click::Edit(Field::Profile),
                false,
            );
            button(
                parent,
                font,
                &format!("Аватар {}", state.prefs.players[0].avatar + 1),
                Click::NextAvatar,
                false,
            );
            if !state.join.is_empty() {
                button(parent, font, "Присоединиться", Click::Join, true);
            }
            if !state.browser {
                button(parent, font, "Назад", Click::Page(Page::Setup), false);
            } else {
                button(
                    parent,
                    font,
                    "История игр",
                    Click::Page(Page::History),
                    false,
                );
            }
        }
        Page::Remote => {
            title(parent, font, "Удалённая игра");
            body(
                parent,
                font,
                if state.prefs.remote.is_empty() {
                    "Введите адрес сервера комнаты"
                } else {
                    state.prefs.remote.as_str()
                },
            );
            button(
                parent,
                font,
                "Адрес сервера",
                Click::Edit(Field::Remote),
                false,
            );
            button(parent, font, "Создать комнату", Click::Remote, true);
            button(parent, font, "Назад", Click::Page(Page::Setup), false);
        }
        Page::Opening => {
            title(parent, font, "Подключение…");
            button(parent, font, "Отмена", Click::Back, false);
        }
        Page::Game => {
            if state.offline {
                title(parent, font, "Восстанавливаем связь");
                body(parent, font, "Ход продолжится после переподключения.");
                button(parent, font, "Выйти", Click::Back, false);
            } else if let Some(view) = &state.view {
                draw_match(parent, font, state, view);
            }
        }
    }
    if !state.msg.is_empty() {
        body(parent, font, &state.msg);
    }
}

fn format_label(format: Format) -> &'static str {
    match format {
        Format::Alternating => "По очереди",
        Format::Rounds => "Раунды",
    }
}

fn settings_controls(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    settings: GameSettings,
) {
    row(parent, |child| {
        for format in [Format::Alternating, Format::Rounds] {
            button(
                child,
                font,
                format_label(format),
                Click::Format(format),
                settings.format == format,
            );
        }
    });
    if settings.format == Format::Rounds {
        body(parent, font, "Слов в раунде");
        row(parent, |child| {
            for size in ROUND_SIZES {
                button(
                    child,
                    font,
                    &size.to_string(),
                    Click::RoundSize(size),
                    settings.word_count() == usize::from(size),
                );
            }
        });
    }
    body(
        parent,
        font,
        if settings.format == Format::Rounds {
            "Сложность · время на раунд"
        } else {
            "Сложность · время на слово"
        },
    );
    row(parent, |child| {
        for option in Difficulty::ALL {
            let mut preview = settings;
            preview.difficulty = option;
            button(
                child,
                font,
                &format!("{} с", preview.seconds()),
                Click::Difficulty(option),
                settings.difficulty == option,
            );
        }
    });
}

fn draw_history(parent: &mut ChildSpawnerCommands, font: &Handle<Font>, state: &State) {
    title(parent, font, "История игр");
    button(parent, font, "К списку игр", Click::Page(Page::Home), false);
    let pages = state.history.page_count();
    if pages == 0 {
        body(parent, font, "Здесь появятся результаты сыгранных партий.");
        return;
    }
    let page = state.history_page.min(pages - 1);
    if pages > 1 {
        row(parent, |child| {
            if page > 0 {
                button(child, font, "Новее", Click::HistoryPage(page - 1), false);
            }
            if page + 1 < pages {
                button(child, font, "Старее", Click::HistoryPage(page + 1), false);
            }
        });
        body(parent, font, format!("Страница {} из {pages}", page + 1));
    }
    for record in state.history.page(page) {
        panel(parent, WHITE, |child| {
            text(
                child,
                font,
                format!(
                    "{} · {}",
                    record.title(),
                    format_label(record.settings.format)
                ),
                22.0,
                INK,
            );
            body(child, font, record.date());
            body(child, font, record.settings_label());
            let difficulty = match record.settings.difficulty {
                Difficulty::Easy => "Легко",
                Difficulty::Normal => "Обычно",
                Difficulty::Hard => "Сложно",
            };
            body(
                child,
                font,
                if record.settings.format == Format::Rounds {
                    format!("{difficulty} · Сыграно раундов: {}", record.rounds)
                } else {
                    difficulty.to_owned()
                },
            );
            for seat in Seat::ALL {
                let i = seat.index();
                text(
                    child,
                    font,
                    format!(
                        "{} · отгадано {} · пасов {}",
                        record.players[i].name, record.guesses[i], record.passes[i]
                    ),
                    17.0,
                    INK,
                );
            }
            let status = match record.phase {
                Phase::Finished => record
                    .winner
                    .map(|winner| format!("Победитель — {}", record.players[winner.index()].name))
                    .unwrap_or_else(|| "Ничья".into()),
                Phase::Interrupted => "Матч прерван".into(),
                _ => "Промежуточный итог".into(),
            };
            body(child, font, status);
        });
    }
}

fn draw_match(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    state: &State,
    view: &Snapshot,
) {
    let rounds = view.settings.format == Format::Rounds;
    if view.phase == Phase::Lobby {
        title(
            parent,
            font,
            match view.mode {
                Mode::Lan => "Комната рядом",
                Mode::Remote => "Удалённая комната",
                Mode::Shared => "Угадай слово",
            },
        );
        for seat in Seat::ALL {
            match &view.profiles[seat.index()] {
                Some(profile) => panel(parent, AVATARS[profile.avatar as usize % 8], |child| {
                    text(
                        child,
                        font,
                        format!(
                            "{} · {}",
                            profile.name,
                            if view.online[seat.index()] {
                                "в комнате"
                            } else {
                                "связь потеряна"
                            }
                        ),
                        20.0,
                        INK,
                    );
                }),
                None => body(parent, font, "Ждём второго игрока"),
            }
        }
        if view.seat == Seat::Host && view.profiles[1].is_none() {
            if let Some(qr) = &state.qr {
                parent.spawn((
                    ImageNode::new(qr.clone()),
                    Node {
                        width: px(190),
                        height: px(190),
                        ..default()
                    },
                ));
            }
            if view.mode == Mode::Lan {
                body(
                    parent,
                    font,
                    "С приложением сканируйте внутри него. Без приложения откройте QR камерой.",
                );
            }
            if let Some(invite) = &state.invite {
                button(parent, font, "Скопировать ссылку", Click::Copy, true);
                if cfg!(not(any(target_os = "android", target_os = "ios"))) {
                    body(
                        parent,
                        font,
                        invite
                            .chars()
                            .collect::<Vec<_>>()
                            .chunks(32)
                            .map(|part| part.iter().collect::<String>())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
            }
        }
        if view.seat == Seat::Host {
            settings_controls(parent, font, view.settings);
            if view.online == [true; 2] && voice_ready(view) {
                button(
                    parent,
                    font,
                    "Начать матч",
                    Click::Match(Action::StartMatch),
                    true,
                );
            }
        } else {
            body(
                parent,
                font,
                format!(
                    "{} · {} слов · {} с {}",
                    format_label(view.settings.format),
                    view.settings.word_count(),
                    view.settings.seconds(),
                    if rounds {
                        "на раунд"
                    } else {
                        "на слово"
                    }
                ),
            );
        }
    } else if view.phase == Phase::RoundEnd {
        title(parent, font, &format!("Итог раунда {}", view.round));
        body(
            parent,
            font,
            format!(
                "{} · отгадано {} из {}",
                name(view, view.active.other()),
                view.round_guesses,
                view.settings.word_count()
            ),
        );
        for seat in Seat::ALL {
            panel(parent, WHITE, |child| {
                text(
                    child,
                    font,
                    format!(
                        "{} · всего отгадано {}",
                        name(view, seat),
                        view.guesses[seat.index()]
                    ),
                    21.0,
                    INK,
                );
            });
        }
        if view.online == [true; 2] && voice_ready(view) {
            button(
                parent,
                font,
                "Следующий раунд",
                Click::Match(Action::NextRound),
                true,
            );
        }
        button(
            parent,
            font,
            "Завершить матч",
            Click::Match(Action::FinishMatch),
            false,
        );
    } else if view.phase == Phase::Finished {
        title(
            parent,
            font,
            &view
                .winner
                .map(|winner| format!("Победитель — {}", name(view, winner)))
                .unwrap_or_else(|| "Ничья".into()),
        );
        for seat in Seat::ALL {
            panel(parent, WHITE, |child| {
                text(
                    child,
                    font,
                    if rounds {
                        format!(
                            "{} · отгадано {}",
                            name(view, seat),
                            view.guesses[seat.index()]
                        )
                    } else {
                        format!("{} · пасов {}", name(view, seat), view.passes[seat.index()])
                    },
                    21.0,
                    INK,
                )
            });
        }
        if (view.seat == Seat::Host || view.mode == Mode::Shared)
            && view.online == [true; 2]
            && voice_ready(view)
        {
            button(parent, font, "Реванш", Click::Match(Action::Rematch), true);
        }
    } else if view.phase == Phase::Interrupted {
        title(parent, font, "Матч прерван");
        body(
            parent,
            font,
            "Второй игрок вышел или связь не восстановилась.",
        );
    } else {
        body(
            parent,
            font,
            if rounds {
                format!(
                    "Раунд {} · слово {} из {}",
                    view.round,
                    view.turn + 1,
                    view.settings.word_count()
                )
            } else {
                format!("Ход {} из {}", view.turn + 1, view.settings.word_count())
            },
        );
        if state.wide {
            parent
                .spawn(Node {
                    column_gap: px(22),
                    align_items: AlignItems::FlexStart,
                    ..default()
                })
                .with_children(|top| {
                    for (main_side, grow) in [(true, 1.2), (false, 1.0)] {
                        top.spawn(Node {
                            flex_direction: FlexDirection::Column,
                            flex_basis: px(0),
                            flex_grow: grow,
                            row_gap: px(12),
                            min_width: px(0),
                            ..default()
                        })
                        .with_children(|column| {
                            if main_side {
                                draw_word(column, font, state, view);
                            } else {
                                draw_turn_controls(column, font, view);
                            }
                        });
                    }
                });
        } else {
            draw_word(parent, font, state, view);
            draw_turn_controls(parent, font, view);
        }
    }
    if view.mode == Mode::Remote && view.online == [true; 2] && view.phase != Phase::Interrupted {
        if view.external_votes == [true; 2] {
            body(parent, font, "Внешний звонок согласован обоими");
        } else {
            let status = view.voice[view.seat.index()];
            row(parent, |child| {
                if status == VoiceState::Live {
                    button(
                        child,
                        font,
                        if state.muted {
                            "Включить микрофон"
                        } else {
                            "Выключить микрофон"
                        },
                        Click::Mute,
                        false,
                    );
                } else {
                    button(
                        child,
                        font,
                        if status == VoiceState::Connecting {
                            "Переподключить голос"
                        } else {
                            "Подключить голос"
                        },
                        Click::Voice,
                        false,
                    );
                }
                if matches!(
                    view.phase,
                    Phase::Lobby | Phase::Paused | Phase::Ready | Phase::RoundEnd
                ) {
                    button(
                        child,
                        font,
                        if view.external_votes[view.seat.index()] {
                            "Ждём согласия · отменить"
                        } else {
                            "Играть через другой звонок"
                        },
                        Click::Match(Action::ExternalVoice(
                            !view.external_votes[view.seat.index()],
                        )),
                        false,
                    );
                }
            });
        }
    }
    if view.phase != Phase::RoundEnd {
        button(
            parent,
            font,
            if view.phase == Phase::Finished {
                "К списку игр"
            } else {
                "Выйти"
            },
            Click::Back,
            false,
        );
    }
}

fn draw_word(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    state: &State,
    view: &Snapshot,
) {
    let rounds = view.settings.format == Format::Rounds;
    panel(parent, CARD, |child| {
        text(
            child,
            font,
            format!("{} · объясняет", name(view, view.active)),
            21.0,
            MINT,
        );
        if matches!(view.phase, Phase::Playing | Phase::Paused) {
            child.spawn((
                Text::new(state.seconds().to_string()),
                TextFont {
                    font: font.clone().into(),
                    font_size: FontSize::Px(56.0),
                    ..default()
                },
                TextColor(WHITE),
                TimeText,
            ));
        }
        let value = if let Some(word) = &view.word {
            word.to_uppercase()
        } else if view.phase == Phase::Playing {
            format!("{}…", view.initials[view.turn])
        } else if view.phase == Phase::Paused {
            "Пауза".into()
        } else if view.mode == Mode::Shared {
            format!("Передайте телефон игроку «{}»", name(view, view.active))
        } else {
            if rounds {
                "Подготовка к раунду".into()
            } else {
                "Подготовка к ходу".into()
            }
        };
        text(
            child,
            font,
            value,
            if view.phase == Phase::Playing {
                37.0
            } else {
                24.0
            },
            WHITE,
        );
        if view.phase == Phase::Playing {
            text(
                child,
                font,
                if view.seat == view.active {
                    "Объясни своими словами"
                } else {
                    "Скажи ответ вслух"
                },
                18.0,
                WHITE,
            );
        }
    });
}

fn draw_turn_controls(parent: &mut ChildSpawnerCommands, font: &Handle<Font>, view: &Snapshot) {
    let rounds = view.settings.format == Format::Rounds;
    for (chunk, initials) in view.initials.chunks(5).enumerate() {
        row(parent, |child| {
            for (column, letter) in initials.iter().enumerate() {
                let index = chunk * 5 + column;
                let color = match view.outcomes.get(index) {
                    Some(Outcome::Guessed) => MINT,
                    Some(Outcome::Passed | Outcome::TimedOut) => CORAL,
                    None if index == view.turn => AVATARS[0],
                    None => WHITE,
                };
                child
                    .spawn((
                        Node {
                            width: px(44),
                            height: px(44),
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            border_radius: BorderRadius::all(px(11)),
                            ..default()
                        },
                        BackgroundColor(color),
                    ))
                    .with_children(|child| text(child, font, letter.to_string(), 23.0, INK));
            }
        });
    }
    if view.phase == Phase::Paused {
        body(
            parent,
            font,
            match view.pause {
                Some(PauseReason::Voice) => "Голосовая связь прервалась",
                Some(PauseReason::Background) => "Ход остановлен, пока приложение было свёрнуто",
                _ => "Ждём восстановления соединения",
            },
        );
    }
    if view.seat == view.active {
        match view.phase {
            Phase::Ready if view.online == [true; 2] && voice_ready(view) => button(
                parent,
                font,
                if rounds {
                    "Начать раунд"
                } else {
                    "Начать мой ход"
                },
                Click::Match(Action::StartTurn),
                true,
            ),
            Phase::Paused if view.online == [true; 2] && voice_ready(view) => button(
                parent,
                font,
                if rounds {
                    "Продолжить раунд"
                } else {
                    "Продолжить ход"
                },
                Click::Match(Action::ResumeTurn),
                true,
            ),
            Phase::Playing => row(parent, |child| {
                button(child, font, "Пас", Click::Match(Action::Pass), false);
                button(child, font, "Угадано", Click::Match(Action::Guessed), true);
            }),
            _ => {}
        }
    }
}

fn voice_ready(view: &Snapshot) -> bool {
    view.mode != Mode::Remote
        || view.voice == [VoiceState::Live; 2]
        || view.external_votes == [true; 2]
}
