use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::obs::{OVERLAY, PLUGIN};
use crate::registry::Registry;
use crate::testing::{Notes, World, payload};

fn put_in(world: &World, folders: &[PathBuf]) -> Result<(), Trouble> {
    install(&world.computer, &payload(), folders, &[], Hive::User, &mut Notes::default())
}

fn take_out(world: &World, folders: &[PathBuf], others: &[Noted]) -> Result<Vec<PathBuf>, Trouble> {
    remove(&world.computer, folders, others, Hive::User, &mut Notes::default())
}

fn read(folder: &Path, name: &str) -> String {
    std::fs::read_to_string(obs::modules(folder).join(name)).unwrap_or_default()
}

fn has_old_program(folder: &Path) -> bool {
    obs::modules(folder).join(OVERLAY).exists()
}

fn put_older(folder: &Path) {
    for name in OURS {
        std::fs::write(obs::modules(folder).join(name), "older").unwrap();
    }
}

fn entry(registry: &Registry) -> [Vec<(String, Value)>; 2] {
    [registry.values(Hive::User, ENTRY), registry.values(Hive::User, COPIES)]
}

fn no_scraps(world: &World) {
    let scraps: Vec<String> = world
        .files()
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| name.contains(".old") || name.contains(".new"))
        .collect();
    assert!(scraps.is_empty(), "{scraps:?}");
}

#[test]
fn a_first_installation_puts_everything_in_place_and_a_removal_takes_it_all_away() {
    let world = World::new();
    let folders = [world.installed_obs("33.0.3"), world.steam_obs("32.0.0")];
    let before = world.files();
    let mut notes = Notes::default();
    install(&world.computer, &payload(), &folders, &[], Hive::User, &mut notes).unwrap();
    for folder in &folders {
        assert_eq!(read(folder, PLUGIN), "the new plugin");
    }
    let own = own_folder(&world.computer, Hive::User);
    assert_eq!(std::fs::read(own.join(UNINSTALLER)).unwrap(), b"MZ the installer");
    for paper in ["LICENSE.txt", "NOTICE.txt", "THIRD-PARTY.txt", "THIRD-PARTY-LICENSES.txt"] {
        assert!(own.join(paper).is_file(), "{paper}");
    }
    let text = |name| world.computer.registry.text(Hive::User, ENTRY, name).unwrap();
    assert_eq!((text("DisplayVersion").as_str(), text("Publisher").as_str()), (VERSION, "OXOPOHA"));
    assert_eq!(text("UninstallString"), format!("\"{}\" --uninstall", own.join(UNINSTALLER).display()));
    assert_eq!(noted(&world.computer).len(), 2);
    let steps: Vec<usize> = notes.progress.iter().map(|(done, _)| *done).collect();
    assert_eq!(steps, [0, 1, 2, 3]);
    no_scraps(&world);

    let removed = take_out(&world, &folders, &[]).unwrap();
    assert_eq!(removed.len(), 2);
    assert_eq!(world.files(), before);
    assert!(!listed(&world.computer, Hive::User) && !own.exists());
}

#[test]
fn an_update_replaces_old_files_even_read_only_ones_and_removes_copies_elsewhere() {
    let world = World::new();
    let obs = world.installed_obs("33.0.3");
    put_older(&obs);
    let plugin = obs::modules(&obs).join(PLUGIN);
    let mut permissions = std::fs::metadata(&plugin).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&plugin, permissions).unwrap();
    let shared = world.computer.places.program_data.join(r"obs-studio\plugins\stream_chat");
    let inside = obs.join(r"plugins\stream_chat");
    for folder in [shared.join(r"bin\64bit"), inside.clone()] {
        std::fs::create_dir_all(&folder).unwrap();
        for name in OURS {
            std::fs::write(folder.join(name), "older still").unwrap();
        }
    }
    put_in(&world, std::slice::from_ref(&obs)).unwrap();
    assert_eq!(read(&obs, PLUGIN), "the new plugin");
    assert!(!has_old_program(&obs));
    assert!(!shared.exists() && !inside.exists());
    assert!(shared.parent().unwrap().is_dir() && obs.join("plugins").is_dir(), "folders of others stay");
    no_scraps(&world);
}

/// Has each step fail in turn, with an error that is not worth waiting for.
fn at_every_step(prepare: impl Fn(&World) -> PathBuf, work: impl Fn(&World, &Path) -> Result<(), Trouble>) -> usize {
    for step in 0.. {
        let mut world = World::new();
        let obs = prepare(&world);
        let before = (world.files(), entry(&world.computer.registry));
        let count = std::sync::Arc::new(AtomicUsize::new(0));
        let counted = count.clone();
        world.computer.obstacle = Some(Box::new(move |change, _| {
            // Deleting is how the old state is restored and how the end is tidied: not a step.
            if change != Change::Delete && counted.fetch_add(1, Ordering::Relaxed) == step {
                return Err(io::Error::from_raw_os_error(112));
            }
            Ok(())
        }));
        let result = work(&world, &obs);
        if count.load(Ordering::Relaxed) <= step {
            result.unwrap();
            return step;
        }
        let trouble = result.unwrap_err();
        assert!(trouble.kind == Kind::DiskFull && trouble.restored, "step {step}: {trouble:?}");
        assert_eq!((world.files(), entry(&world.computer.registry)), before, "step {step}");
    }
    unreachable!()
}

#[test]
fn a_failure_at_any_step_leaves_everything_as_it_was() {
    let first = at_every_step(|world| world.installed_obs("33.0.3"), |world, obs| put_in(world, &[obs.to_path_buf()]));
    assert!(first >= 12, "{first} steps");
    let update = |world: &World| {
        let obs = world.installed_obs("33.0.3");
        put_in(world, std::slice::from_ref(&obs)).unwrap();
        put_older(&obs);
        obs
    };
    let second = at_every_step(update, |world, obs| put_in(world, &[obs.to_path_buf()]));
    assert!(second > first, "{second} steps");
    let removal = at_every_step(update, |world, obs| take_out(world, &[obs.to_path_buf()], &[]).map(drop));
    assert_eq!(removal, 2);
}

#[test]
fn a_file_an_antivirus_takes_is_reported_as_that() {
    let mut world = World::new();
    let obs = world.installed_obs("33.0.3");
    put_older(&obs);
    let before = world.files();
    world.computer.obstacle = Some(Box::new(|change, path| {
        if change == Change::Rename && path.to_string_lossy().ends_with("uninstall.exe.new") {
            std::fs::write(path, "")?;
        }
        Ok(())
    }));
    let trouble = put_in(&world, std::slice::from_ref(&obs)).unwrap_err();
    assert_eq!((trouble.kind, trouble.restored), (Kind::Antivirus, true));
    assert!(trouble.path.ends_with(UNINSTALLER));
    assert_eq!(world.files(), before);
}

#[test]
fn a_file_somebody_holds_is_reported_with_its_name() {
    use std::os::windows::fs::OpenOptionsExt;
    let world = World::new();
    let obs = world.installed_obs("33.0.3");
    put_older(&obs);
    let before = world.files();
    // Not the plugin: that is in place by then and has to be put back.
    let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(obs::modules(&obs).join(OVERLAY)).unwrap();
    let trouble = put_in(&world, std::slice::from_ref(&obs)).unwrap_err();
    drop(held);
    assert_eq!((trouble.kind, trouble.restored), (Kind::InUse, true));
    assert!(trouble.path.ends_with(OVERLAY));
    assert_eq!(world.files(), before);
}

#[test]
fn a_folder_that_may_not_be_written_or_is_gone_is_reported_as_that() {
    let world = World::new();
    let obs = world.installed_obs("33.0.3");
    assert!(!needs_rights(&world.computer, std::slice::from_ref(&obs), true));
    world.protect(&obs);
    assert!(needs_rights(&world.computer, std::slice::from_ref(&obs), true));
    assert!(!needs_rights(&world.computer, std::slice::from_ref(&obs), false), "there is nothing to take out");
    let trouble = put_in(&world, &[obs]).unwrap_err();
    assert_eq!((trouble.kind, trouble.restored), (Kind::NoRights, true));
    let trouble = put_in(&world, &[world.root.join("no such OBS")]).unwrap_err();
    assert_eq!(trouble.kind, Kind::Missing);
}

#[test]
fn an_installation_that_was_cut_off_is_put_right_by_the_next_one() {
    let world = World::new();
    let obs = world.installed_obs("33.0.3");
    let modules = obs::modules(&obs);
    // The power failed between moving the old file away and naming the new one.
    std::fs::write(modules.join("stream_chat.dll.old"), "older").unwrap();
    std::fs::write(modules.join("stream_chat.dll.new"), "half").unwrap();
    // And the installer of an earlier version, once between the same steps and once after them.
    std::fs::write(modules.join("stream-chat-overlay.exe.old"), "older").unwrap();
    std::fs::write(modules.join("stream-chat-overlay.exe.new"), "half").unwrap();
    for finished in [false, true] {
        if finished {
            std::fs::write(modules.join("stream-chat-overlay.exe.old"), "older").unwrap();
            std::fs::write(modules.join(OVERLAY), "newer").unwrap();
        }
        put_in(&world, std::slice::from_ref(&obs)).unwrap();
        assert_eq!(read(&obs, PLUGIN), "the new plugin");
        assert!(!has_old_program(&obs));
        no_scraps(&world);
    }
}

#[test]
fn a_running_uninstaller_leaves_its_folder_all_the_same() {
    let world = World::new();
    let obs = world.installed_obs("33.0.3");
    put_in(&world, std::slice::from_ref(&obs)).unwrap();
    let own = own_folder(&world.computer, Hive::User);
    let mut running = world.run(&own.join(UNINSTALLER), "Stream Chat");
    take_out(&world, std::slice::from_ref(&obs), &[]).unwrap();
    assert!(!own.exists());
    let left = || std::fs::read_dir(&world.computer.places.temp).unwrap().count();
    assert_eq!(left(), 1);
    running.kill().unwrap();
    running.wait().unwrap();
    // The next removal tidies up after it.
    put_in(&world, std::slice::from_ref(&obs)).unwrap();
    take_out(&world, &[obs], &[]).unwrap();
    assert_eq!(left(), 0);
}

#[test]
fn settings_stay_unless_nobody_needs_them_and_they_are_not_wanted() {
    let world = World::new();
    let (installed, steam) = (world.installed_obs("33.0.3"), world.steam_obs("32.0.0"));
    let portable = world.portable_obs("Portable", "33.0.3");
    let shared = obs::settings(&world.computer, &installed);
    let own = obs::settings(&world.computer, &portable);
    assert!(shared.starts_with(&world.computer.places.roaming) && own.starts_with(&portable));
    for folder in [&shared, &own] {
        std::fs::create_dir_all(folder.join("overlay-web")).unwrap();
        std::fs::write(folder.join("config.json"), "{}").unwrap();
    }
    let both = [installed.clone(), portable.clone()];
    assert_eq!(
        settings(&world.computer, &both, &[], false),
        [Settings::Kept(shared.clone()), Settings::Kept(own.clone())]
    );
    assert!(shared.is_dir() && own.is_dir());
    let stays = [(steam.display().to_string(), String::new())];
    assert_eq!(
        settings(&world.computer, &both, &stays, true),
        [Settings::Shared(shared.clone()), Settings::Deleted(own.clone())]
    );
    assert!(shared.is_dir() && !own.exists() && own.parent().unwrap().is_dir());
    assert_eq!(settings(&world.computer, &[installed, steam], &[], true), [Settings::Deleted(shared.clone())]);
    assert!(!shared.exists());
    assert!(settings(&world.computer, &both, &[], true).is_empty());
}

#[test]
fn removing_from_one_obs_keeps_the_entry_for_the_other() {
    let world = World::new();
    let (one, two) = (world.installed_obs("33.0.3"), world.steam_obs("32.0.0"));
    put_in(&world, &[one.clone(), two.clone()]).unwrap();
    let stays = [(two.display().to_string(), VERSION.to_owned())];
    take_out(&world, &[one], &stays).unwrap();
    assert_eq!(noted(&world.computer), stays);
    assert_eq!(world.computer.registry.text(Hive::User, ENTRY, "Publisher").as_deref(), Some("OXOPOHA"));
    assert!(own_folder(&world.computer, Hive::User).join(UNINSTALLER).is_file());
    assert_eq!(read(&two, PLUGIN), "the new plugin");
}

#[test]
fn the_program_of_an_earlier_version_is_ended_and_removed_only_where_the_new_one_goes() {
    let world = World::new();
    let (one, two) = (world.installed_obs("33.0.3"), world.portable_obs("Portable", "33.0.3"));
    let mut mine = world.run(&obs::modules(&one).join(OVERLAY), "Stream Chat");
    let mut other = world.run(&obs::modules(&two).join(OVERLAY), "Stream Chat");
    close_overlay(&world.computer, std::slice::from_ref(&one));
    mine.wait().unwrap();
    assert!(other.try_wait().unwrap().is_none());
    put_in(&world, std::slice::from_ref(&one)).unwrap();
    assert!(!has_old_program(&one) && has_old_program(&two));
    other.kill().unwrap();
    other.wait().unwrap();
}
