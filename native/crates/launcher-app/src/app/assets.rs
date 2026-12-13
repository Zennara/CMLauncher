use super::{Entry, Game, Job, Launcher, Port};
use crate::{block_art, local_art, redux_install::Installer};
use eframe::egui::{self, TextureHandle};
use image::RgbaImage;
use launcher_core::LauncherStore;
use std::path::Path;

#[derive(Default)]
pub(super) struct TitleArt {
    icon: Option<TextureHandle>,
    pub(super) wordmark: Option<TextureHandle>,
    pub(super) backdrop: Option<TextureHandle>,
}

pub(super) struct Artwork {
    redux_icon: TextureHandle,
    originals: [TitleArt; 3],
    has_local_blocks: bool,
    pub(super) blocks: Vec<(String, TextureHandle)>,
}

impl Artwork {
    pub(super) fn fallback(ctx: &egui::Context) -> Self {
        Self {
            redux_icon: redux_icon(ctx),
            originals: Default::default(),
            has_local_blocks: false,
            blocks: block_textures(ctx, block_art::fallbacks()),
        }
    }

    fn load(
        ctx: &egui::Context,
        store: &LauncherStore,
        steam: Option<&Path>,
        online: bool,
    ) -> (Self, Option<local_art::GameArt>) {
        let sources = local_art::Sources::discover(store, steam);
        let mut resurrection = sources.load_resurrection();
        local_art::resurrection::fill(
            &mut resurrection,
            &store.root().join("artwork/resurrection"),
            &Default::default(),
        );
        let missing = (online
            && (resurrection.icon.is_none()
                || resurrection.wordmark.is_none()
                || resurrection.backdrop.is_none()))
        .then(|| resurrection.clone());
        let originals = [
            sources.load(Game::Cmz),
            sources.load(Game::Cmw),
            resurrection,
        ]
        .map(|art| title_texture(ctx, art));
        let prepared: Vec<_> = Installer::new(store)
            .ok()
            .and_then(|i| i.prepared_art_directory())
            .into_iter()
            .collect();
        let icons = block_art::load(
            sources.content(Game::Cmz),
            &prepared,
            &store.root().join("artwork"),
        );
        (
            Self {
                redux_icon: redux_icon(ctx),
                originals,
                has_local_blocks: icons.is_some(),
                blocks: block_textures(ctx, icons.unwrap_or_else(block_art::fallbacks)),
            },
            missing,
        )
    }

    pub(super) fn set_resurrection(&mut self, art: TitleArt) {
        self.originals[2] = art;
    }

    pub(super) fn title(&self, entry: Entry) -> Option<&TitleArt> {
        match entry {
            Entry::Game(Game::Cmz) => Some(&self.originals[0]),
            Entry::Game(Game::Cmw) => Some(&self.originals[1]),
            Entry::Resurrection => Some(&self.originals[2]),
            Entry::Port(_) => None,
        }
    }

    pub(super) fn sidebar_icon(&self, entry: Entry) -> Option<&TextureHandle> {
        let key = match entry {
            Entry::Port(Port::CmzRedux) => return Some(&self.redux_icon),
            Entry::Port(_) if !self.has_local_blocks => return None,
            Entry::Port(Port::CmwRedux) => "StoneCrate.png",
            Entry::Port(Port::CmRedux) => "Grass.png",
            _ => return self.title(entry)?.icon.as_ref(),
        };
        self.blocks
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, t)| t)
    }
}

// The 36 px PNG frame from CMZ Redux's shell icon, at twice the sidebar size.
const REDUX_ICON: &[u8] = include_bytes!("../../assets/cmz-redux.png");

fn redux_icon(ctx: &egui::Context) -> TextureHandle {
    let image = image::load_from_memory(REDUX_ICON)
        .expect("bundled CMZ Redux icon")
        .into_rgba8();
    texture(ctx, "CMZ Redux icon", image)
}

#[test]
fn sidebar_uses_the_transparent_small_redux_mark() {
    let icon = image::load_from_memory(REDUX_ICON).unwrap().into_rgba8();
    assert_eq!(icon.dimensions(), (36, 36));
    assert!(icon.pixels().any(|p| p[0] >= 192 && p[3] == 255));
    assert!(icon.pixels().filter(|p| p[3] == 0).count() > 36 * 36 / 4);
}

fn title_texture(ctx: &egui::Context, art: local_art::GameArt) -> TitleArt {
    TitleArt {
        icon: art.icon.map(|im| texture(ctx, "game icon", im)),
        wordmark: art.wordmark.map(|im| texture(ctx, "game title", im)),
        backdrop: art.backdrop.map(|im| texture(ctx, "game background", im)),
    }
}

fn block_textures(
    ctx: &egui::Context,
    images: Vec<(&'static str, RgbaImage)>,
) -> Vec<(String, TextureHandle)> {
    images
        .into_iter()
        .map(|(key, image)| (key.to_owned(), texture(ctx, key, image)))
        .collect()
}

fn texture(ctx: &egui::Context, name: &str, image: RgbaImage) -> TextureHandle {
    let limit = ctx.input(|input| input.max_texture_side).clamp(1, 2048) as u32;
    let image = if image.width().max(image.height()) > limit {
        image::DynamicImage::ImageRgba8(image)
            .resize(limit, limit, image::imageops::FilterType::Triangle)
            .into_rgba8()
    } else {
        image
    };
    ctx.load_texture(
        name,
        egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ),
        egui::TextureOptions::LINEAR,
    )
}

impl Launcher {
    pub(super) fn poll_artwork(&mut self, ctx: &egui::Context) {
        if !self.artwork_dirty || self.artwork_loading {
            return;
        }
        self.artwork_dirty = false;
        self.artwork_loading = true;
        let store = self.store.clone();
        let steam = self.settings.steam_root.clone();
        let online = self
            .artwork_session
            .as_ref()
            .map(std::sync::Arc::downgrade)
            .unwrap_or_default();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let (art, missing) =
                Artwork::load(&ctx, &store, steam.as_deref(), online.strong_count() > 0);
            if tx.send(Job::Artwork(Box::new(art))).is_err() {
                return;
            }
            ctx.request_repaint();
            let result = missing.map(|mut art| {
                local_art::resurrection::fill(
                    &mut art,
                    &store.root().join("artwork/resurrection"),
                    &online,
                );
                title_texture(&ctx, art)
            });
            let _ = tx.send(Job::ResurrectionReady(result));
            ctx.request_repaint();
        });
    }
}
