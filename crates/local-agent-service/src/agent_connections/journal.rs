use super::{ConnectionAccess, Result, Reviews, fail};
use local_agent_core::providers::files;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Mutex};
use uuid::Uuid;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    grant: Option<ConnectionAccess>,
    reviews: Reviews,
}

pub(crate) struct Journal {
    path: PathBuf,
    saved: Mutex<Result<Saved>>,
}

impl Journal {
    pub(crate) fn open(path: PathBuf) -> Self {
        let saved = (|| {
            let file = files::read(&path).map_err(|_| fail("connection_journal_unavailable"))?;
            match file.bytes {
                None => Ok(Saved::default()),
                Some(bytes) if file.stamp.mode & 0o077 == 0 => serde_json::from_slice(&bytes)
                    .map_err(|_| fail("connection_journal_unavailable")),
                Some(_) => Err(fail("connection_journal_unavailable")),
            }
        })();
        Self {
            path,
            saved: Mutex::new(saved),
        }
    }

    fn read<T>(&self, inspect: impl FnOnce(&Saved) -> T) -> Result<T> {
        let saved = self.saved.lock().map_err(|_| fail("unavailable"))?;
        Ok(inspect(saved.as_ref().map_err(Clone::clone)?))
    }

    fn change<T>(&self, edit: impl FnOnce(&mut Saved) -> Result<T>) -> Result<T> {
        let mut saved = self.saved.lock().map_err(|_| fail("unavailable"))?;
        let mut next = saved.as_ref().map_err(Clone::clone)?.clone();
        let result = edit(&mut next)?;
        let bytes = serde_json::to_vec(&next).map_err(|_| fail("invalid_record"))?;
        if bytes.len() as u64 > files::LIMIT {
            return Err(fail("resource_limit"));
        }
        if files::atomic_write(&self.path, &bytes, 0o600).is_err() {
            // A failed directory sync can follow replacement of the file.
            *saved = Self::open(self.path.clone())
                .saved
                .into_inner()
                .unwrap_or_else(|_| Err(fail("connection_journal_unavailable")));
            return Err(fail("connection_journal_unavailable"));
        }
        *saved = Ok(next);
        Ok(result)
    }

    pub(super) fn visit(&self, mut inspect: impl FnMut(&Reviews)) -> Result<()> {
        self.read(|saved| inspect(&saved.reviews))
    }

    pub(crate) fn grant(&self) -> Result<Option<ConnectionAccess>> {
        self.read(|saved| saved.grant.clone())
    }

    pub(crate) fn authorize(&self, access: &ConnectionAccess) -> Result<()> {
        files::checked_path(&access.directory).map_err(|_| fail("permission_denied"))?;
        self.change(|saved| {
            if saved.grant.is_none() {
                saved.grant = Some(ConnectionAccess {
                    grant: Some(Uuid::new_v4().to_string()),
                    remembered: true,
                    ..access.clone()
                });
            }
            Ok(())
        })
    }

    pub(crate) fn revoke(&self) -> Result<()> {
        self.change(|saved| {
            *saved = Saved::default();
            Ok(())
        })
    }

    pub(super) fn reviews(&self, grant: Option<&str>) -> Result<Reviews> {
        self.read(|saved| {
            check_grant(saved, grant)?;
            Ok(saved.reviews.clone())
        })?
    }

    pub(super) fn edit_reviews<T>(
        &self,
        grant: Option<&str>,
        edit: impl FnOnce(&mut Reviews) -> Result<T>,
    ) -> Result<T> {
        self.change(|saved| {
            check_grant(saved, grant)?;
            edit(&mut saved.reviews)
        })
    }
}

fn check_grant(saved: &Saved, grant: Option<&str>) -> Result<()> {
    if grant.is_some()
        && saved
            .grant
            .as_ref()
            .and_then(|access| access.grant.as_deref())
            == grant
    {
        Ok(())
    } else {
        Err(fail("grant_revoked"))
    }
}
