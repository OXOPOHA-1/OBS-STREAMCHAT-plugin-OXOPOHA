//! One installation or removal from start to end: waits until OBS is closed, gets the rights it
//! needs, has the files changed and tidies up. The window and the silent mode both run this.

use std::path::PathBuf;

use crate::computer::{Computer, key};
use crate::engine::{self, Listener, Noted, Settings};
use crate::log;
use crate::obs;
use crate::payload::Payload;
use crate::registry::Hive;
use crate::trouble::{Kind, Trouble};
use crate::worker;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Install,
    Remove { delete_settings: bool },
}

/// What is to be done, and where.
#[derive(Clone, Debug)]
pub struct Order {
    pub task: Task,
    pub folders: Vec<PathBuf>,
}

/// What the job tells while it goes on.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// OBS is open; the job goes on by itself when it is closed.
    Waiting,
    Working,
    /// Windows is asking for administrator rights.
    Asking,
    Progress(usize, usize),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub removed: Vec<PathBuf>,
    pub settings: Vec<Settings>,
}

/// How a job is run: whom it tells, and whether it may wait.
pub struct Run<'a> {
    pub computer: &'a Computer,
    pub payload: Option<&'a Payload>,
    pub news: &'a mut dyn FnMut(News),
    /// `None`: do not wait for OBS to be closed. Otherwise says whether the person gave up.
    pub cancelled: Option<&'a dyn Fn() -> bool>,
    /// The window the administrator prompt belongs to.
    pub window: isize,
}

impl Listener for Run<'_> {
    fn progress(&mut self, done: usize, of: usize) {
        (self.news)(News::Progress(done, of));
    }

    fn log(&mut self, line: &str) {
        log::write(self.computer, line);
    }
}

/// The OBS folders that have the plugin, as written down, and keep it.
fn others(computer: &Computer, folders: &[PathBuf]) -> Vec<Noted> {
    let mut noted = engine::noted(computer);
    noted.retain(|(folder, _)| {
        let folder = PathBuf::from(folder);
        !folders.iter().any(|chosen| key(chosen) == key(&folder))
            && obs::program(&folder).is_file()
            && !engine::present(computer, &folder).is_empty()
    });
    noted
}

/// The folders the plugin was put into whose OBS is not there any more. Steam, for example, leaves behind what it has not
/// brought itself.
fn left_behind(computer: &Computer, folders: &[PathBuf]) -> Vec<PathBuf> {
    let noted = engine::noted(computer).into_iter().map(|(folder, _)| PathBuf::from(folder));
    let mut found: Vec<PathBuf> = noted
        .filter(|folder| !obs::program(folder).is_file() && !engine::present(computer, folder).is_empty())
        .filter(|folder| !folders.iter().any(|chosen| key(chosen) == key(folder)))
        .collect();
    found.dedup_by_key(|folder| key(folder));
    found
}

impl Run<'_> {
    /// Does it. `Ok(None)`: the person gave up waiting.
    pub fn run(&mut self, order: &Order) -> Result<Option<Outcome>, Trouble> {
        let mut order = order.clone();
        if order.task != Task::Install {
            order.folders.extend(left_behind(self.computer, &order.folders));
        }
        self.log(&format!("--- {} {:?}", engine::VERSION, order));
        let result = self.attempt(&order);
        match &result {
            Ok(Some(outcome)) => self.log(&format!("done: {outcome:?}")),
            Ok(None) => self.log("given up while OBS was open"),
            Err(trouble) => self.log(&format!("failed: {trouble:?}")),
        }
        result
    }

    fn attempt(&mut self, order: &Order) -> Result<Option<Outcome>, Trouble> {
        loop {
            if !self.wait_for_obs(&order.folders)? {
                return Ok(None);
            }
            (self.news)(News::Working);
            match self.change(order) {
                // Started again in the last moment.
                Err(trouble) if trouble.kind == Kind::ObsRunning && self.cancelled.is_some() => {}
                result => return result.map(Some),
            }
        }
    }

    /// Returns false if the person gave up.
    fn wait_for_obs(&mut self, folders: &[PathBuf]) -> Result<bool, Trouble> {
        let mut open = obs::in_the_way(self.computer, folders);
        let Some(process) = open.first() else { return Ok(true) };
        let Some(cancelled) = self.cancelled else {
            return Err(Trouble::new(Kind::ObsRunning, std::path::Path::new(""), format!("process {}", process.id)));
        };
        (self.news)(News::Waiting);
        while !open.is_empty() {
            if cancelled() {
                return Ok(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
            open = obs::in_the_way(self.computer, folders);
        }
        Ok(true)
    }

    fn change(&mut self, order: &Order) -> Result<Outcome, Trouble> {
        let computer = self.computer;
        let others = others(computer, &order.folders);
        let adding = order.task == Task::Install;
        // With administrator rights the entry is made for everybody: they may be the rights of
        // another account, whose own part of the registry is of no use to this person.
        let hive = if computer.administrator() { Hive::Machine } else { Hive::User };
        let mut outcome = Outcome::default();
        if engine::needs_rights(computer, &order.folders, adding) {
            engine::close_overlay(computer, &order.folders);
            (self.news)(News::Asking);
            outcome.removed = worker::run_with_rights(self, order, &others)?;
        } else {
            outcome.removed = change_files(computer, self.payload, order, &others, hive, self)?;
        }
        if adding {
            // The entry for everybody lists all copies now.
            if engine::listed(computer, Hive::Machine) {
                engine::drop_user_entry(computer, self);
            }
        } else if others.is_empty() {
            engine::drop_user_entry(computer, self);
        }
        if let Task::Remove { delete_settings } = order.task {
            let known = engine::noted(computer);
            let staying: Vec<Noted> = obs::find(computer, &known, None)
                .into_iter()
                .filter(obs::Obs::has_plugin)
                .map(|obs| (obs.folder.display().to_string(), String::new()))
                .collect();
            outcome.settings = engine::settings(computer, &order.folders, &staying, delete_settings);
        }
        Ok(outcome)
    }
}

/// The part that changes files, in whichever process has the rights for it.
pub fn change_files(
    computer: &Computer,
    payload: Option<&Payload>,
    order: &Order,
    others: &[Noted],
    hive: Hive,
    listener: &mut dyn Listener,
) -> Result<Vec<PathBuf>, Trouble> {
    engine::close_overlay(computer, &order.folders);
    match order.task {
        Task::Install => {
            let nothing =
                || Trouble::new(Kind::Other, std::path::Path::new(""), "this copy of the installer carries no files");
            engine::install(computer, payload.ok_or_else(nothing)?, &order.folders, others, hive, listener)?;
            Ok(Vec::new())
        }
        Task::Remove { .. } => engine::remove(computer, &order.folders, others, hive, listener),
    }
}
