//! The credentials `save --push` can offer a git remote: the SSH agent, the
//! default SSH key files, git's own credential helpers and the default
//! credential. It never prompts, so a private key protected by a passphrase
//! works only through the SSH agent.
//!
//! Adapted from pcu (MIT OR Apache-2.0). The order and the "try each only once"
//! rules follow cargo (`sources/git/utils.rs`), which libgit2 requires: it asks
//! again after every refusal, so a handler that repeats itself loops forever.

use std::path::{Path, PathBuf};

use git2::{Config, Cred, CredentialType, Error};

/// Private keys tried after the SSH agent, in this order.
const DEFAULT_KEY_FILES: [&str; 6] = [
    "id_dsa",
    "id_ecdsa",
    "id_ecdsa_sk",
    "id_ed25519",
    "id_ed25519_sk",
    "id_rsa",
];

/// The private keys that exist in `ssh_dir`, in the order they are tried.
fn default_key_candidates(ssh_dir: &Path) -> Vec<PathBuf> {
    DEFAULT_KEY_FILES
        .iter()
        .map(|name| ssh_dir.join(name))
        .filter(|path| path.is_file())
        .collect()
}

/// The user names offered when libgit2 asks for one: `git`, then the
/// current user.
fn username_candidates(current_user: Option<&str>) -> Vec<String> {
    let mut names = vec!["git".to_string()];
    if let Some(user) = current_user.filter(|user| !user.is_empty() && *user != "git") {
        names.push(user.to_string());
    }
    names
}

pub(crate) struct CredentialHandler {
    config: Config,
    usernames: Vec<String>,
    username_attempts: usize,
    ssh_dir: Option<PathBuf>,
    ssh_attempts: usize,
    ssh_keys: Vec<PathBuf>,
    helper_tried: bool,
}

impl CredentialHandler {
    /// A handler for the current user: their `~/.ssh` and `$USER`.
    pub(crate) fn new(config: Config) -> Self {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .ok();
        Self::with_environment(config, home.map(|h| Path::new(&h).join(".ssh")), user)
    }

    /// A handler that looks for keys in `ssh_dir` and offers `current_user`
    /// as its second user name.
    pub(crate) fn with_environment(
        config: Config,
        ssh_dir: Option<PathBuf>,
        current_user: Option<String>,
    ) -> Self {
        Self {
            config,
            usernames: username_candidates(current_user.as_deref()),
            username_attempts: 0,
            ssh_dir,
            ssh_attempts: 0,
            ssh_keys: Vec::new(),
            helper_tried: false,
        }
    }

    /// The next credential to offer for a request libgit2 made with `allowed`
    /// kinds of credential, or an error once nothing is left to try.
    pub(crate) fn try_next_credential(
        &mut self,
        url: &str,
        username: Option<&str>,
        allowed: CredentialType,
    ) -> Result<Cred, Error> {
        // libgit2 asks for a user name before it asks for an SSH key when the
        // URL names none. It cannot change the name within one connection, so
        // each candidate costs a whole attempt.
        if allowed.contains(CredentialType::USERNAME) {
            let attempt = self.username_attempts;
            self.username_attempts += 1;
            return match self.usernames.get(attempt) {
                Some(name) => Cred::username(name),
                None => Err(Error::from_str("no more username to try")),
            };
        }

        if allowed.contains(CredentialType::SSH_KEY) {
            self.ssh_attempts += 1;
            let user = username.unwrap_or("git");
            if self.ssh_attempts == 1 {
                if let Some(dir) = &self.ssh_dir {
                    self.ssh_keys = default_key_candidates(dir);
                }
                return Cred::ssh_key_from_agent(user);
            }
            return match self.ssh_keys.get(self.ssh_attempts - 2) {
                Some(key) => Cred::ssh_key(user, None, key, None),
                None => Err(Error::from_str("no more ssh keys to try")),
            };
        }

        if allowed.contains(CredentialType::USER_PASS_PLAINTEXT) && !self.helper_tried {
            self.helper_tried = true;
            return Cred::credential_helper(&self.config, url, username);
        }

        if allowed.contains(CredentialType::DEFAULT) {
            return Cred::default();
        }

        Err(Error::from_str("no valid authentication available"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handler(ssh_dir: Option<PathBuf>) -> CredentialHandler {
        CredentialHandler::with_environment(
            Config::new().unwrap(),
            ssh_dir,
            Some("someone".to_string()),
        )
    }

    fn kind(cred: &Cred) -> u32 {
        cred.credtype()
    }

    fn key_dir(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            std::fs::write(dir.path().join(name), "key").unwrap();
        }
        dir
    }

    #[test]
    fn default_keys_are_the_existing_files_in_listed_order() {
        let dir = key_dir(&[
            "id_rsa",
            "id_ed25519",
            "id_ecdsa",
            "unrelated",
            "id_rsa.pub",
        ]);

        let found: Vec<_> = default_key_candidates(dir.path())
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();

        assert_eq!(found, ["id_ecdsa", "id_ed25519", "id_rsa"]);
    }

    #[test]
    fn a_missing_ssh_directory_has_no_default_keys() {
        let dir = tempfile::tempdir().unwrap();

        assert!(default_key_candidates(&dir.path().join("absent")).is_empty());
    }

    #[test]
    fn a_directory_named_like_a_key_is_not_a_key() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("id_rsa")).unwrap();

        assert!(default_key_candidates(dir.path()).is_empty());
    }

    #[test]
    fn user_names_are_git_then_the_current_user() {
        assert_eq!(username_candidates(Some("someone")), ["git", "someone"]);
        assert_eq!(username_candidates(None), ["git"]);
        assert_eq!(
            username_candidates(Some("git")),
            ["git"],
            "a repeat would only waste an attempt"
        );
    }

    #[test]
    fn a_username_request_offers_each_candidate_once_then_gives_up() {
        let mut creds = handler(None);
        let url = "ssh://example.test/o/r.git";
        let ask = CredentialType::USERNAME;

        let first = creds.try_next_credential(url, None, ask).unwrap();
        let second = creds.try_next_credential(url, None, ask).unwrap();
        let third = creds
            .try_next_credential(url, None, ask)
            .err()
            .expect("refused");

        assert_eq!(kind(&first), CredentialType::USERNAME.bits());
        assert_eq!(kind(&second), CredentialType::USERNAME.bits());
        assert!(third.message().contains("no more username"), "{third}");
    }

    #[test]
    fn ssh_tries_the_agent_first_then_each_key_then_stops() {
        let dir = key_dir(&["id_ed25519", "id_rsa"]);
        let mut creds = handler(Some(dir.path().to_path_buf()));
        let url = "git@example.test:o/r.git";
        let ask = CredentialType::SSH_KEY;

        for attempt in 1..=3 {
            let cred = creds.try_next_credential(url, Some("git"), ask);
            assert!(cred.is_ok(), "attempt {attempt}: {:?}", cred.err());
            assert_eq!(kind(&cred.unwrap()), CredentialType::SSH_KEY.bits());
        }

        let exhausted = creds
            .try_next_credential(url, Some("git"), ask)
            .err()
            .expect("every source has been tried");
        assert!(exhausted.message().contains("no more ssh"), "{exhausted}");
    }

    #[test]
    fn ssh_without_keys_offers_only_the_agent() {
        let dir = tempfile::tempdir().unwrap();
        let mut creds = handler(Some(dir.path().to_path_buf()));
        let url = "git@example.test:o/r.git";
        let ask = CredentialType::SSH_KEY;

        assert!(creds.try_next_credential(url, None, ask).is_ok());
        assert!(creds.try_next_credential(url, None, ask).is_err());
    }

    #[test]
    fn ssh_without_a_home_offers_only_the_agent() {
        let mut creds = handler(None);
        let url = "git@example.test:o/r.git";
        let ask = CredentialType::SSH_KEY;

        assert!(creds.try_next_credential(url, None, ask).is_ok());
        assert!(creds.try_next_credential(url, None, ask).is_err());
    }

    fn helper_config(dir: &Path, helper: &str) -> Config {
        let path = dir.join("gitconfig");
        std::fs::write(&path, format!("[credential]\n\thelper = \"{helper}\"\n")).unwrap();
        Config::open(&path).unwrap()
    }

    #[test]
    fn a_credential_helper_supplies_a_password_once() {
        let dir = tempfile::tempdir().unwrap();
        let config = helper_config(
            dir.path(),
            "!f() { echo username=someone; echo password=secret; }; f",
        );
        let mut creds = CredentialHandler::with_environment(config, None, None);
        let url = "https://example.test/o/r.git";
        let ask = CredentialType::USER_PASS_PLAINTEXT;

        let first = creds.try_next_credential(url, None, ask).unwrap();
        let again = creds
            .try_next_credential(url, None, ask)
            .err()
            .expect("refused");

        assert_eq!(kind(&first), CredentialType::USER_PASS_PLAINTEXT.bits());
        assert!(
            again.message().contains("no valid authentication"),
            "{again}"
        );
    }

    #[test]
    fn without_a_helper_the_password_request_fails_and_is_not_repeated() {
        let mut creds = handler(None);
        let url = "https://example.test/o/r.git";
        let ask = CredentialType::USER_PASS_PLAINTEXT;

        assert!(creds.try_next_credential(url, None, ask).is_err());
        let again = creds
            .try_next_credential(url, None, ask)
            .err()
            .expect("refused");
        assert!(
            again.message().contains("no valid authentication"),
            "{again}"
        );
    }

    #[test]
    fn the_default_credential_is_offered_when_nothing_else_is_allowed() {
        let mut creds = handler(None);

        let cred = creds
            .try_next_credential(
                "https://example.test/o/r.git",
                None,
                CredentialType::DEFAULT,
            )
            .unwrap();

        assert_eq!(kind(&cred), CredentialType::DEFAULT.bits());
    }

    #[test]
    fn an_unsupported_request_is_refused() {
        let mut creds = handler(None);

        let err = creds
            .try_next_credential(
                "https://example.test/o/r.git",
                None,
                CredentialType::SSH_MEMORY,
            )
            .err()
            .expect("refused");

        assert!(err.message().contains("no valid authentication"), "{err}");
    }
}
