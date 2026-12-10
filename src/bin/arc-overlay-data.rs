use arc_overlay::{catalog, fetch, maps};
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    simplelog::TermLogger::init(
        log::LevelFilter::Info,
        Default::default(),
        simplelog::TerminalMode::Mixed,
        simplelog::ColorChoice::Auto,
    )?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    anyhow::ensure!(
        args.first().map(String::as_str) == Some("fetch"),
        "usage: arc-overlay-data fetch (--map <id> | --all | --icons) [--force] [--out <dir>]"
    );
    let force = args.iter().any(|a| a == "--force");
    let out = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("data"));
    let icons_only = args.iter().any(|a| a == "--icons");
    anyhow::ensure!(
        !(icons_only && args.iter().any(|a| a == "--map" || a == "--all")),
        "--icons cannot be combined with --map/--all (--map and --all already fetch icons)"
    );
    let src = fetch::HttpTileSource::new();
    if !icons_only {
        let ids: Vec<&str> = if args.iter().any(|a| a == "--all") {
            maps::MAPS.iter().map(|m| m.id).collect()
        } else {
            let i = args
                .iter()
                .position(|a| a == "--map")
                .ok_or_else(|| anyhow::anyhow!("--map <id>, --all or --icons"))?;
            vec![
                args.get(i + 1)
                    .ok_or_else(|| anyhow::anyhow!("--map needs an id"))?
                    .as_str(),
            ]
        };
        for id in ids {
            let def = maps::by_id(id).ok_or_else(|| anyhow::anyhow!("unknown map {id}"))?;
            if let Err(e) = fetch::fetch_map(def, &src, &out, force) {
                log::error!("{id}: {e:#} (existing data kept)");
            }
        }
    }
    fetch::fetch_icons(
        &catalog::Catalog::embedded().icon_paths(),
        &src,
        &out,
        force,
    );
    Ok(())
}
