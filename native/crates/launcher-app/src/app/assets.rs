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
    originals: [TitleArt; 3],
    has_local_blocks: bool,
    pub(super) blocks: Vec<(String, TextureHandle)>,
}

impl Artwork {
    pub(super) fn fallback(ctx: &egui::Context) -> Self {
        Self {
            originals: Default::default(),
            has_local_blocks: false,
            blocks: block_textures(ctx, block_art::fallbacks()),
        }
    }

    fn load(ctx: &egui::Context, store: &LauncherStore, steam: Option<&Path>) -> Self {
        let sources = local_art::Sources::discover(store, steam);
        let originals = [
            sources.load(Game::Cmz),
            sources.load(Game::Cmw),
            sources.load_resurrection(),
        ]
        .map(|art| TitleArt {
            icon: art.icon.map(|im| texture(ctx, "game icon", im)),
            wordmark: art.wordmark.map(|im| texture(ctx, "game title", im)),
            backdrop: art.backdrop.map(|im| texture(ctx, "game background", im)),
        });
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
        Self {
            originals,
            has_local_blocks: icons.is_some(),
            blocks: block_textures(ctx, icons.unwrap_or_else(block_art::fallbacks)),
        }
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
        if matches!(entry, Entry::Port(_)) && !self.has_local_blocks {
            return None;
        }
        let key = match entry {
            Entry::Port(Port::CmzRedux) => "Bloodstone.png",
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
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let art = Artwork::load(&ctx, &store, steam.as_deref());
            let _ = tx.send(Job::Artwork(Box::new(art)));
            ctx.request_repaint();
        });
    }
}
