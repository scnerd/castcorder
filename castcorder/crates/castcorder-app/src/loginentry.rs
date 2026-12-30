//! Which copy of the app the operating system starts at login. An entry of
//! the app's name may start another copy: a development build, or an older
//! install elsewhere. That copy then holds the app's single instance, so the
//! installed one never hosts and its rooms are offline to everyone. So start
//! at login is on only when it starts this copy, and turning it on replaces
//! the entry of any other.

/// The program a startup command line runs: the quoted part, or everything
/// through the first `.exe` (an unquoted path may hold spaces), or the first
/// word.
pub fn program(command: &str) -> &str {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') {
        return rest.split('"').next().unwrap_or_default();
    }
    let lower = c.to_ascii_lowercase();
    let exe = lower
        .match_indices(".exe")
        .map(|(at, m)| at + m.len())
        .find(|end| matches!(lower.as_bytes().get(*end), None | Some(b' ')));
    match exe {
        Some(end) => &c[..end],
        None => c.split(' ').next().unwrap_or_default(),
    }
}

/// Whether the command line starts the Windows program at `exe`.
fn starts(command: &str, exe: &str) -> bool {
    let plain = |p: &str| p.replace('/', "\\").to_lowercase();
    plain(program(command)) == plain(exe)
}

/// Whether the startup file auto-launch wrote (a `.desktop` file on Linux, a
/// launch agent on macOS) starts the program at `exe`.
pub fn file_starts(text: &str, exe: &str) -> bool {
    text.contains(&format!("<string>{exe}</string>"))
        || text
            .lines()
            .filter_map(|l| l.strip_prefix("Exec="))
            .any(|c| {
                c.strip_prefix(exe)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
            })
}

/// One of Windows's startup entries of the app's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The command line it runs.
    pub command: String,
    /// It is not switched off in Task Manager.
    pub enabled: bool,
}

/// The entries Windows runs at login: one for every user of the machine, one
/// for this user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entries {
    /// Every user's, which only an administrator may change.
    pub machine: Option<Entry>,
    /// This user's.
    pub user: Option<Entry>,
}

impl Entries {
    fn enabled(&self) -> impl Iterator<Item = &Entry> {
        [&self.machine, &self.user]
            .into_iter()
            .flatten()
            .filter(|e| e.enabled)
    }

    /// Login starts the program at `exe`, and no other copy.
    pub fn on(&self, exe: &str) -> bool {
        self.enabled().next().is_some() && self.other(exe).is_none()
    }

    /// The other copy login starts, if it starts one.
    pub fn other(&self, exe: &str) -> Option<&str> {
        self.enabled()
            .find(|e| !starts(&e.command, exe))
            .map(|e| program(&e.command))
    }
}

/// Windows's startup entries, in the registry.
#[cfg(windows)]
pub mod registry {
    use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE, Type};

    use super::{Entries, Entry, program};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    /// Task Manager's mark for an entry that is on. An odd first byte is off.
    const ON: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    /// Where one set of entries is kept.
    struct Place {
        root: &'static Key,
        run: String,
        approved: String,
    }

    impl Place {
        fn read(&self, name: &str) -> Option<Entry> {
            let command = self.root.open(&self.run).ok()?.get_string(name).ok()?;
            let mark = self
                .root
                .open(&self.approved)
                .and_then(|k| k.get_value(name));
            let enabled = mark.map_or(true, |v| v.first().is_none_or(|b| b & 1 == 0));
            Some(Entry { command, enabled })
        }

        fn write(&self, name: &str, command: &str) -> windows_registry::Result<()> {
            self.root.create(&self.run)?.set_string(name, command)?;
            self.root
                .create(&self.approved)?
                .set_bytes(name, Type::Bytes, &ON)
        }

        fn remove(&self, name: &str) -> windows_registry::Result<()> {
            if self.read(name).is_none() {
                return Ok(());
            }
            self.root
                .options()
                .write()
                .open(&self.run)?
                .remove_value(name)
        }
    }

    /// The startup entries named `name`, as the program at `exe` sees them.
    pub struct Login {
        machine: Place,
        user: Place,
        name: String,
        exe: String,
    }

    impl Login {
        /// Windows's own entries.
        pub fn new(name: &str, exe: &str) -> Self {
            let place = |root| Place {
                root,
                run: RUN.into(),
                approved: APPROVED.into(),
            };
            Self {
                machine: place(LOCAL_MACHINE),
                user: place(CURRENT_USER),
                name: name.into(),
                exe: exe.into(),
            }
        }

        /// The entries now.
        pub fn entries(&self) -> Entries {
            Entries {
                machine: self.machine.read(&self.name),
                user: self.user.read(&self.name),
            }
        }

        /// Start this program at login (this user's entry, never the
        /// machine's, even as an administrator), or do not. Either way an
        /// enabled machine entry goes, unless it already does what is wanted;
        /// when Windows refuses that, nothing changes.
        pub fn set(&self, want: bool) -> Result<(), String> {
            let machine = self.entries().machine.filter(|e| e.enabled);
            if let Some(e) = machine
                && !(want && super::starts(&e.command, &self.exe))
                && let Err(why) = self.machine.remove(&self.name)
            {
                tracing::warn!(error = %why, command = %e.command, "machine-wide startup entry not removed");
                return Err(format!(
                    "Windows starts {} at login for every user. Turn it off in Task Manager > \
                     Startup apps as an administrator, then try again.",
                    program(&e.command)
                ));
            }
            if want {
                let command = format!("\"{}\" --hidden", self.exe);
                self.user.write(&self.name, &command)
            } else {
                self.user.remove(&self.name)
            }
            .map_err(|e| format!("start at login did not change: {e}"))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The real registry, under a key of the test's own.
        #[test]
        fn turning_it_on_replaces_another_copys_entry() {
            let root = format!(r"Software\castcorder-test-{}", std::process::id());
            let place = |who: &str| Place {
                root: CURRENT_USER,
                run: format!(r"{root}\{who}\Run"),
                approved: format!(r"{root}\{who}\Approved"),
            };
            let exe = r"E:\Program Files\Castcorder\castcorder-app.exe";
            let l = Login {
                machine: place("machine"),
                user: place("user"),
                name: "Castcorder".into(),
                exe: exe.into(),
            };
            assert_eq!(l.entries(), Entries::default());
            l.set(false).unwrap();

            let old = r"D:\src\target\release\castcorder-app.exe --hidden";
            l.machine.write(&l.name, old).unwrap();
            assert!(!l.entries().on(exe));
            l.set(true).unwrap();
            let now = l.entries();
            assert!(now.on(exe), "{now:?}");
            assert_eq!(now.machine, None);

            // Switched off in Task Manager, then on again here.
            let mut off = ON;
            off[0] = 3;
            CURRENT_USER
                .create(&l.user.approved)
                .unwrap()
                .set_bytes(&l.name, Type::Bytes, &off)
                .unwrap();
            assert!(!l.entries().on(exe));
            l.set(true).unwrap();
            assert!(l.entries().on(exe));

            l.set(false).unwrap();
            assert_eq!(l.entries(), Entries::default());
            CURRENT_USER.remove_tree(&root).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"E:\Program Files\Castcorder\castcorder-app.exe";
    const OLD: &str = r"D:\Python\castcorder\target\release\castcorder-app.exe --hidden";

    fn entry(command: &str, enabled: bool) -> Option<Entry> {
        Some(Entry {
            command: command.into(),
            enabled,
        })
    }

    #[test]
    fn the_program_of_a_command_line() {
        for (command, want) in [
            (format!("\"{EXE}\" --hidden"), EXE),
            (format!("{EXE} --hidden"), EXE),
            (EXE.to_string(), EXE),
            (r"C:\a.exeter\b.exe -x".into(), r"C:\a.exeter\b.exe"),
            ("/usr/bin/app --hidden".into(), "/usr/bin/app"),
            (String::new(), ""),
        ] {
            assert_eq!(program(&command), want, "{command}");
        }
    }

    #[test]
    fn it_is_on_only_when_login_starts_this_copy() {
        let ours = format!("{} --hidden", EXE.to_uppercase());
        let on = |machine, user| Entries { machine, user }.on(EXE);
        assert!(!on(None, None));
        assert!(on(None, entry(&ours, true)));
        assert!(on(entry(&ours, true), None));
        assert!(!on(None, entry(&ours, false)), "off in Task Manager");
        assert!(!on(entry(OLD, true), None), "only another copy starts");
        assert!(!on(entry(OLD, true), entry(&ours, true)), "both start");
        assert!(on(entry(OLD, false), entry(&ours, true)));
    }

    #[test]
    fn the_other_copy_is_named() {
        let e = Entries {
            machine: entry(OLD, true),
            user: None,
        };
        assert_eq!(e.other(EXE), OLD.strip_suffix(" --hidden"));
    }

    #[test]
    fn a_startup_file_of_another_copy_is_not_this_ones() {
        let desktop = "[Desktop Entry]\nName=Castcorder\nExec=/opt/My Apps/app --hidden\n";
        assert!(file_starts(desktop, "/opt/My Apps/app"));
        assert!(!file_starts(desktop, "/opt/My Apps/ap"));
        assert!(!file_starts(desktop, "/usr/bin/app"));
        let agent = "<array><string>/A.app/Contents/MacOS/a</string><string>--hidden</string>";
        assert!(file_starts(agent, "/A.app/Contents/MacOS/a"));
        assert!(!file_starts(agent, "/B.app/Contents/MacOS/a"));
    }
}
