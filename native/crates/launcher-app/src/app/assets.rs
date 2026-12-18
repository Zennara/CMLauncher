use super::{Entry, Game, Job, Launcher, Port};
use crate::{block_art, local_art, redux_install::Installer};
use eframe::egui::{self, TextureHandle};
use image::RgbaImage;
use launcher_core::LauncherStore;
use std::path::Path;

#[derive(Clone, Default)]
pub(super) struct TitleArt {
    icon: Option<TextureHandle>,
    pub(super) wordmark: Option<TextureHandle>,
    pub(super) backdrop: Option<TextureHandle>,
}

pub(super) struct Artwork {
    redux: TitleArt,
    originals: [TitleArt; 3],
    has_local_blocks: bool,
    pub(super) blocks: Vec<(String, TextureHandle)>,
}

impl Artwork {
    pub(super) fn fallback(ctx: &egui::Context) -> Self {
        Self {
            redux: TitleArt {
                icon: Some(bundled_texture(ctx, "CMZ Redux icon", REDUX_ICON)),
                ..Default::default()
            },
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
        mut redux: TitleArt,
    ) -> (Self, Option<local_art::GameArt>) {
        // Decode once on the artwork worker and reuse both textures across library refreshes.
        redux
            .wordmark
            .get_or_insert_with(|| bundled_texture(ctx, "CMZ Redux logo", REDUX_LOGO));
        redux
            .backdrop
            .get_or_insert_with(|| bundled_texture(ctx, "CMZ Redux background", REDUX_BACKGROUND));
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
        let artwork = store.root().join("artwork");
        let icons = block_art::load(
            sources.content(Game::Cmz),
            &prepared,
            &artwork,
        );
        let has_local_blocks = icons.is_some();
        let mut blocks = icons.unwrap_or_else(block_art::fallbacks);
        if let Some(warfare) = block_art::load_warfare(sources.content(Game::Cmw), &artwork) {
            blocks.extend(warfare);
        }
        (
            Self {
                redux,
                originals,
                has_local_blocks,
                blocks: block_textures(ctx, blocks),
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
            Entry::Port(Port::CmzRedux) => Some(&self.redux),
            Entry::Port(_) => None,
        }
    }

    pub(super) fn sidebar_icon(&self, entry: Entry) -> Option<&TextureHandle> {
        let key = match entry {
            Entry::Port(Port::CmwRedux) if self.has_local_blocks => "StoneCrate.png",
            Entry::Port(Port::CmRedux) if self.has_local_blocks => "Grass.png",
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
const REDUX_LOGO: &[u8] = include_bytes!("../../assets/cmz-redux-logo.png");
const REDUX_BACKGROUND: &[u8] = include_bytes!("../../assets/cmz-redux-background.png");

fn bundled_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> TextureHandle {
    let image = image::load_from_memory(bytes).expect(name).into_rgba8();
    texture(ctx, name, image)
}

#[test]
fn sidebar_uses_the_transparent_small_redux_mark() {
    let icon = image::load_from_memory(REDUX_ICON).unwrap().into_rgba8();
    assert_eq!(icon.dimensions(), (36, 36));
    assert!(icon.pixels().any(|p| p[0] >= 192 && p[3] == 255));
    assert!(icon.pixels().filter(|p| p[3] == 0).count() > 36 * 36 / 4);
}

#[test]
fn redux_logo_is_transparent_over_the_play_page_background() {
    let logo = image::load_from_memory(REDUX_LOGO).unwrap().into_rgba8();
    assert_eq!(logo.dimensions(), (1024, 688));
    assert!(logo.pixels().any(|p| p[3] == 255));
    assert!(logo.pixels().filter(|p| p[3] == 0).count() > 1024 * 688 / 4);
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
        let redux = self.artwork.redux.clone();
        let steam = self.settings.steam_root.clone();
        let online = self
            .artwork_session
            .as_ref()
            .map(std::sync::Arc::downgrade)
            .unwrap_or_default();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let (art, missing) = Artwork::load(
                &ctx,
                &store,
                steam.as_deref(),
                online.strong_count() > 0,
                redux,
            );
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
