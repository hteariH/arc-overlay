//! cargo run --release --example render_fixture -- tests/fixtures/dam_mid.png out.png
use arc_overlay::{
    catalog::{Catalog, Legend},
    config::Config,
    detector::{Detection, Detector},
    maps, markers, project, render,
    selection::Selection,
    sprites::Sprites,
    text::Text,
};
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let shot = image::open(&a[1])?;
    let (w, h) = (shot.width() as f64, shot.height() as f64);
    let cfg = Config::default();
    let r = &cfg.regions;
    let regions = arc_overlay::config::Regions {
        tab: r.tab.scaled(w, h),
        viewport: r.viewport.scaled(w, h),
        detect: r.detect.scaled(w, h),
        panels: r.panels.iter().map(|p| p.scaled(w, h)).collect(),
    };
    let mut det = Detector::load(std::path::Path::new("data"))?;
    let Detection::Found(view) = det.detect(&shot.to_luma8(), &regions, false) else {
        anyhow::bail!("map not found")
    };
    let dir = arc_overlay::fetch::map_dir(std::path::Path::new("data"), view.map_id);
    let meta: arc_overlay::fetch::MapMeta =
        serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json"))?)?;
    let ms = markers::load_markers(&dir.join("markers.json"))?;
    let legend = Legend::build(&Catalog::embedded(), ms.iter());
    let pm = project::PreparedMap::new(
        &ms,
        maps::by_id(view.map_id).unwrap().coord_map(meta.tile_px),
        &legend,
    );
    let sel = Selection::new(&cfg.show, &legend);
    let sprites = Sprites::build(
        &legend,
        &std::path::Path::new("data").join("icons"),
        cfg.marker_size() * h as f32 / 2160.0,
    );
    let pts = project::visible(&pm, &view, &regions, &sel);
    let mut pix = tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
    let frame = render::Frame {
        points: &pts,
        view: Some(&view),
        viewport: regions.viewport,
        panels: &regions.panels,
        debug: Some(format!(
            "{} votes={} s={:.3}",
            view.map_id, view.votes, view.ref_to_screen.s
        )),
        hint: None,
    };
    render::draw(&mut pix, &sprites, &frame, Text::load().as_ref());
    let mut base = shot.to_rgba8();
    let over = image::RgbaImage::from_raw(w as u32, h as u32, pix.data().to_vec()).unwrap();
    image::imageops::overlay(&mut base, &over, 0, 0);
    base.save(&a[2])?;
    println!("{} markers drawn", pts.len());
    Ok(())
}
