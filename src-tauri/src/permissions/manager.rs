use std::path::{Path, PathBuf};

use super::error::PermissionError;
use super::path_util::{is_within_root, resolve_existing_path, resolve_for_evaluate};
use super::types::{DirectoryGrant, FsOperation, PermissionDecision, RuleEffect};

#[derive(Debug, Clone)]
struct DirectoryRule {
    id: String,
    root: PathBuf,
    effect: RuleEffect,
    operation: FsOperation,
}

#[derive(Debug, Clone)]
struct OneShotAllow {
    path: PathBuf,
    operation: FsOperation,
}

/// Directory permission rules. Standing grants may be restored from durable storage;
/// one-shot allows remain process-scoped only.
#[derive(Debug, Default)]
pub struct PermissionManager {
    rules: Vec<DirectoryRule>,
    one_shots: Vec<OneShotAllow>,
    next_id: u64,
}

impl PermissionManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace standing rules with previously persisted grants (one-shots untouched).
    ///
    /// Does not re-validate that roots still exist on disk — paths were checked at
    /// grant time. Used on app startup after loading from SQLite.
    pub fn restore_grants(&mut self, grants: &[DirectoryGrant]) {
        self.rules.clear();
        self.next_id = 0;
        for grant in grants {
            if let Some(n) = grant
                .id
                .strip_prefix("grant-")
                .and_then(|suffix| suffix.parse::<u64>().ok())
            {
                self.next_id = self.next_id.max(n);
            }
            self.rules.push(DirectoryRule {
                id: grant.id.clone(),
                root: PathBuf::from(&grant.path),
                effect: grant.effect,
                operation: grant.operation,
            });
        }
    }

    pub fn list_grants(&self) -> Vec<DirectoryGrant> {
        self.rules
            .iter()
            .map(|rule| DirectoryGrant {
                id: rule.id.clone(),
                path: rule.root.to_string_lossy().into_owned(),
                operation: rule.operation,
                effect: rule.effect,
            })
            .collect()
    }

    /// Authorize `operation` for an existing directory.
    pub fn grant_directory(
        &mut self,
        path: impl AsRef<Path>,
        operation: FsOperation,
    ) -> Result<DirectoryGrant, PermissionError> {
        let resolved = resolve_existing_path(path.as_ref())?;
        if !resolved.is_dir() {
            return Err(PermissionError::NotADirectory(resolved));
        }

        if let Some(existing) = self.rules.iter().find(|rule| {
            rule.effect == RuleEffect::Allow
                && rule.operation == operation
                && is_within_root(&rule.root, &resolved)
                && is_within_root(&resolved, &rule.root)
        }) {
            return Ok(DirectoryGrant {
                id: existing.id.clone(),
                path: existing.root.to_string_lossy().into_owned(),
                operation: existing.operation,
                effect: existing.effect,
            });
        }

        let grant = self.insert_rule(resolved, RuleEffect::Allow, operation);
        Ok(grant)
    }

    /// Record an explicit deny for a directory (tests; not exposed via commands yet).
    #[allow(dead_code)]
    pub fn deny_directory(
        &mut self,
        path: impl AsRef<Path>,
        operation: FsOperation,
    ) -> Result<DirectoryGrant, PermissionError> {
        let resolved = resolve_existing_path(path.as_ref())?;
        if !resolved.is_dir() {
            return Err(PermissionError::NotADirectory(resolved));
        }
        Ok(self.insert_rule(resolved, RuleEffect::Deny, operation))
    }

    pub fn revoke_grant(&mut self, id: &str) -> Result<(), PermissionError> {
        let before = self.rules.len();
        self.rules.retain(|rule| rule.id != id);
        if self.rules.len() == before {
            return Err(PermissionError::UnknownGrant(id.to_string()));
        }
        Ok(())
    }

    /// Decide whether `path` may perform `operation` under current rules.
    pub fn evaluate(
        &self,
        path: impl AsRef<Path>,
        operation: FsOperation,
    ) -> Result<PermissionDecision, PermissionError> {
        let candidate = resolve_for_evaluate(path.as_ref())?;
        Ok(self.evaluate_resolved(&candidate, operation))
    }

    /// Grant a one-time allow for a specific resolved path (ask-flow approval).
    pub fn add_one_shot_allow(&mut self, path: impl AsRef<Path>, operation: FsOperation) {
        self.one_shots.push(OneShotAllow {
            path: path.as_ref().to_path_buf(),
            operation,
        });
    }

    /// Remove a previously granted one-shot allow after the approved tool runs.
    pub fn consume_one_shot_allow(&mut self, path: impl AsRef<Path>, operation: FsOperation) {
        let path = path.as_ref();
        if let Some(index) = self.one_shots.iter().position(|entry| {
            entry.operation == operation
                && is_within_root(path, &entry.path)
                && is_within_root(&entry.path, path)
        }) {
            self.one_shots.remove(index);
        } else if let Some(index) = self
            .one_shots
            .iter()
            .position(|entry| entry.operation == operation && is_within_root(path, &entry.path))
        {
            self.one_shots.remove(index);
        }
    }

    fn evaluate_resolved(&self, candidate: &Path, operation: FsOperation) -> PermissionDecision {
        let mut best_effect: Option<RuleEffect> = None;
        let mut best_len = 0usize;

        for rule in &self.rules {
            if rule.operation != operation {
                continue;
            }
            if !is_within_root(candidate, &rule.root) {
                continue;
            }

            let specificity = rule.root.as_os_str().len();
            match best_effect {
                None => {
                    best_effect = Some(rule.effect);
                    best_len = specificity;
                }
                Some(current) => {
                    if specificity > best_len {
                        best_effect = Some(rule.effect);
                        best_len = specificity;
                    } else if specificity == best_len && rule.effect == RuleEffect::Deny {
                        best_effect = Some(RuleEffect::Deny);
                    } else if specificity == best_len
                        && current == RuleEffect::Allow
                        && rule.effect == RuleEffect::Allow
                    {
                        // Keep the first allow when tied.
                    }
                }
            }
        }

        for one_shot in &self.one_shots {
            if one_shot.operation != operation {
                continue;
            }
            if !is_within_root(candidate, &one_shot.path) {
                continue;
            }
            let specificity = one_shot.path.as_os_str().len();
            if best_effect.is_none() || specificity >= best_len {
                if best_effect == Some(RuleEffect::Deny) && specificity == best_len {
                    // Persistent deny at equal specificity still wins.
                    continue;
                }
                best_effect = Some(RuleEffect::Allow);
                best_len = specificity.max(best_len);
            }
        }

        match best_effect {
            Some(RuleEffect::Deny) => PermissionDecision::Deny,
            Some(RuleEffect::Allow) => PermissionDecision::Allow,
            None => PermissionDecision::Ask,
        }
    }

    fn insert_rule(
        &mut self,
        root: PathBuf,
        effect: RuleEffect,
        operation: FsOperation,
    ) -> DirectoryGrant {
        self.next_id += 1;
        let id = format!("grant-{}", self.next_id);
        let grant = DirectoryGrant {
            id: id.clone(),
            path: root.to_string_lossy().into_owned(),
            operation,
            effect,
        };
        self.rules.push(DirectoryRule {
            id,
            root,
            effect,
            operation,
        });
        grant
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pilot-perm-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn grant_and_revoke_round_trip() {
        let root = temp_dir("grant");
        let mut manager = PermissionManager::new();

        let grant = manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");
        assert_eq!(grant.effect, RuleEffect::Allow);
        assert_eq!(grant.operation, FsOperation::Read);
        assert_eq!(manager.list_grants().len(), 1);

        manager.revoke_grant(&grant.id).expect("revoke");
        assert!(manager.list_grants().is_empty());
        assert!(matches!(
            manager.evaluate(&root, FsOperation::Read),
            Ok(PermissionDecision::Ask)
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_grants_preserves_ids_and_evaluation() {
        let root = temp_dir("restore");
        let nested = root.join("docs");
        fs::create_dir_all(&nested).expect("nested");

        let mut manager = PermissionManager::new();
        manager.restore_grants(&[DirectoryGrant {
            id: "grant-7".into(),
            path: root.to_string_lossy().into_owned(),
            operation: FsOperation::Read,
            effect: RuleEffect::Allow,
        }]);

        assert_eq!(manager.list_grants().len(), 1);
        assert_eq!(manager.list_grants()[0].id, "grant-7");
        assert_eq!(
            manager
                .evaluate(nested.join("a.txt"), FsOperation::Read)
                .expect("evaluate"),
            PermissionDecision::Allow
        );

        let next = manager
            .grant_directory(&root, FsOperation::Write)
            .expect("new grant");
        assert_eq!(next.id, "grant-8");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn no_rule_asks() {
        let root = temp_dir("ask");
        let manager = PermissionManager::new();
        let decision = manager
            .evaluate(root.join("notes.txt"), FsOperation::Read)
            .expect("evaluate");
        assert_eq!(decision, PermissionDecision::Ask);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn allow_covers_descendants() {
        let root = temp_dir("allow");
        let nested = root.join("docs");
        fs::create_dir_all(&nested).expect("nested");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");

        assert_eq!(
            manager
                .evaluate(nested.join("a.txt"), FsOperation::Read)
                .expect("evaluate"),
            PermissionDecision::Allow
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deny_wins_over_broader_allow() {
        let root = temp_dir("deny-wins");
        let secret = root.join("secret");
        fs::create_dir_all(&secret).expect("secret");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("allow root");
        manager
            .deny_directory(&secret, FsOperation::Read)
            .expect("deny secret");

        assert_eq!(
            manager
                .evaluate(secret.join("x.txt"), FsOperation::Read)
                .expect("evaluate"),
            PermissionDecision::Deny
        );
        assert_eq!(
            manager
                .evaluate(root.join("public.txt"), FsOperation::Read)
                .expect("evaluate"),
            PermissionDecision::Allow
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn more_specific_allow_beats_broader_deny() {
        let root = temp_dir("specific-allow");
        let blocked = root.join("blocked");
        let allowed = blocked.join("allowed");
        fs::create_dir_all(&allowed).expect("allowed");

        let mut manager = PermissionManager::new();
        manager
            .deny_directory(&blocked, FsOperation::Read)
            .expect("deny");
        manager
            .grant_directory(&allowed, FsOperation::Read)
            .expect("allow nested");

        assert_eq!(
            manager
                .evaluate(allowed.join("ok.txt"), FsOperation::Read)
                .expect("evaluate"),
            PermissionDecision::Allow
        );
        assert_eq!(
            manager
                .evaluate(blocked.join("nope.txt"), FsOperation::Read)
                .expect("evaluate"),
            PermissionDecision::Deny
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn revoke_removes_access() {
        let root = temp_dir("revoke");
        let mut manager = PermissionManager::new();
        let grant = manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");
        assert_eq!(
            manager.evaluate(&root, FsOperation::Read).expect("eval"),
            PermissionDecision::Allow
        );

        manager.revoke_grant(&grant.id).expect("revoke");
        assert_eq!(
            manager.evaluate(&root, FsOperation::Read).expect("eval"),
            PermissionDecision::Ask
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reject_file_as_grant_target() {
        let root = temp_dir("file-grant");
        let file = root.join("notes.txt");
        fs::write(&file, "hi").expect("write");

        let mut manager = PermissionManager::new();
        let err = manager
            .grant_directory(&file, FsOperation::Read)
            .expect_err("must fail");
        assert!(matches!(err, PermissionError::NotADirectory(_)));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn duplicate_grant_is_idempotent() {
        let root = temp_dir("dup");
        let mut manager = PermissionManager::new();
        let first = manager
            .grant_directory(&root, FsOperation::Read)
            .expect("first");
        let second = manager
            .grant_directory(&root, FsOperation::Read)
            .expect("second");
        assert_eq!(first.id, second.id);
        assert_eq!(manager.list_grants().len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn read_grant_does_not_allow_write() {
        let root = temp_dir("read-not-write");
        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant read");

        assert_eq!(
            manager.evaluate(&root, FsOperation::Read).expect("read"),
            PermissionDecision::Allow
        );
        assert_eq!(
            manager.evaluate(&root, FsOperation::Write).expect("write"),
            PermissionDecision::Ask
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn write_grant_does_not_allow_read() {
        let root = temp_dir("write-not-read");
        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Write)
            .expect("grant write");

        assert_eq!(
            manager.evaluate(&root, FsOperation::Write).expect("write"),
            PermissionDecision::Allow
        );
        assert_eq!(
            manager.evaluate(&root, FsOperation::Read).expect("read"),
            PermissionDecision::Ask
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn read_and_write_grants_are_independent() {
        let root = temp_dir("both-ops");
        let mut manager = PermissionManager::new();
        let read = manager
            .grant_directory(&root, FsOperation::Read)
            .expect("read");
        let write = manager
            .grant_directory(&root, FsOperation::Write)
            .expect("write");

        assert_ne!(read.id, write.id);
        assert_eq!(manager.list_grants().len(), 2);
        assert_eq!(
            manager.evaluate(&root, FsOperation::Read).expect("read"),
            PermissionDecision::Allow
        );
        assert_eq!(
            manager.evaluate(&root, FsOperation::Write).expect("write"),
            PermissionDecision::Allow
        );

        manager.revoke_grant(&write.id).expect("revoke write");
        assert_eq!(
            manager.evaluate(&root, FsOperation::Read).expect("read"),
            PermissionDecision::Allow
        );
        assert_eq!(
            manager.evaluate(&root, FsOperation::Write).expect("write"),
            PermissionDecision::Ask
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn delete_grant_does_not_allow_read_or_write() {
        let root = temp_dir("delete-not-rw");
        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Delete)
            .expect("grant delete");

        assert_eq!(
            manager.evaluate(&root, FsOperation::Delete).expect("delete"),
            PermissionDecision::Allow
        );
        assert_eq!(
            manager.evaluate(&root, FsOperation::Read).expect("read"),
            PermissionDecision::Ask
        );
        assert_eq!(
            manager.evaluate(&root, FsOperation::Write).expect("write"),
            PermissionDecision::Ask
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn read_and_write_grants_do_not_allow_delete() {
        let root = temp_dir("rw-not-delete");
        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant read");
        manager
            .grant_directory(&root, FsOperation::Write)
            .expect("grant write");

        assert_eq!(
            manager.evaluate(&root, FsOperation::Read).expect("read"),
            PermissionDecision::Allow
        );
        assert_eq!(
            manager.evaluate(&root, FsOperation::Write).expect("write"),
            PermissionDecision::Allow
        );
        assert_eq!(
            manager.evaluate(&root, FsOperation::Delete).expect("delete"),
            PermissionDecision::Ask
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn read_write_and_delete_grants_are_independent() {
        let root = temp_dir("three-ops");
        let mut manager = PermissionManager::new();
        let read = manager
            .grant_directory(&root, FsOperation::Read)
            .expect("read");
        let write = manager
            .grant_directory(&root, FsOperation::Write)
            .expect("write");
        let delete = manager
            .grant_directory(&root, FsOperation::Delete)
            .expect("delete");

        assert_ne!(read.id, write.id);
        assert_ne!(write.id, delete.id);
        assert_ne!(read.id, delete.id);
        assert_eq!(manager.list_grants().len(), 3);
        assert_eq!(
            manager.evaluate(&root, FsOperation::Delete).expect("delete"),
            PermissionDecision::Allow
        );

        manager.revoke_grant(&delete.id).expect("revoke delete");
        assert_eq!(
            manager.evaluate(&root, FsOperation::Read).expect("read"),
            PermissionDecision::Allow
        );
        assert_eq!(
            manager.evaluate(&root, FsOperation::Write).expect("write"),
            PermissionDecision::Allow
        );
        assert_eq!(
            manager.evaluate(&root, FsOperation::Delete).expect("delete"),
            PermissionDecision::Ask
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unknown_revoke_fails() {
        let mut manager = PermissionManager::new();
        let err = manager.revoke_grant("missing").expect_err("must fail");
        assert!(matches!(err, PermissionError::UnknownGrant(_)));
    }
}
