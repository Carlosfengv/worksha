//! Local paraphrases for reviewed operations. The language patterns are
//! independent of projects and values. A fragment cannot nominate a task.
use super::Hints;

// Each family has a canonical operation and several ways a person might
// ask about it. Keep function words where they change the sense of verbs.
struct Evidence {
    event: &'static [&'static str],
    intent: &'static [&'static str],
}

struct Family {
    separated: Option<Evidence>,
    operation: &'static [&'static str],
    questions: &'static [&'static str],
}

const FAMILIES: &[Family] = &[
    Family {
        operation: &["expiry", "expiration", "expired", "valid until"],
        questions: &["no longer valid", "stops being valid", "good until"],
        separated: Some(Evidence {
            event: &[
                "voucher",
                "credential",
                "credentials",
                "certificate",
                "passcode",
                "access token",
            ],
            intent: &[
                "how long",
                "stop working",
                "still valid",
                "good for",
                "usable until",
                "can i still use",
                "expire",
            ],
        }),
    },
    Family {
        operation: &["alarm", "alert threshold", "anomaly detection"],
        questions: &["raise the alarm", "set off an alarm", "alert kicks in"],
        separated: Some(Evidence {
            event: &["alarm", "alert", "warning"],
            intent: &[
                "trigger",
                "triggers",
                "triggered",
                "raise",
                "raises",
                "raised",
                "fires",
                "go off",
                "goes off",
                "kicks in",
                "threshold",
            ],
        }),
    },
    Family {
        separated: Some(Evidence {
            event: &["admin", "administrator", "admins"],
            intent: &[
                "edits",
                "activity",
                "changes",
                "actions",
                "audit history",
                "change records",
            ],
        }),
        operation: &["audit log", "activity log", "change history", "audit trail"],
        questions: &[
            "who changed what",
            "who did what",
            "track changes",
            "trace changes",
            "admin actions",
            "admin changes",
            "admin activity",
            "changes made by",
            "history of changes",
            "record of changes",
            "change history",
            "history of edits",
            "audit trail",
            "activity history",
        ],
    },
    Family {
        separated: Some(Evidence {
            event: &["outage", "incident", "fault", "breakdown", "disruption"],
            intent: &[
                "respond",
                "acknowledge",
                "confirm",
                "acknowledged",
                "responded",
                "confirmed",
            ],
        }),
        operation: &[
            "incident response",
            "incident acknowledgement",
            "response time",
        ],
        questions: &[
            "respond to an incident",
            "acknowledge an outage",
            "acknowledge a problem",
            "acknowledge a fault",
            "confirm a fault",
            "confirm an incident",
            "respond to a failure",
            "respond to an outage",
            "react to a breakdown",
            "on call to respond",
            "on call to acknowledge",
        ],
    },
    Family {
        separated: Some(Evidence {
            event: &["transactions", "accounts", "payments", "books", "ledger"],
            intent: &[
                "reconciled",
                "reconcile",
                "reconciling",
                "balance",
                "reconciliation",
                "match up",
            ],
        }),
        operation: &["reconciliation", "account verification", "verify accounts"],
        questions: &[
            "balance the books",
            "close the books",
            "check the books",
            "match up payments",
            "reconcile accounts",
            "reconcile the daily",
            "reconcile transactions",
            "reconcile the books",
            "transaction reconciliation",
            "daily reconciliation",
            "payment reconciliation",
            "bank reconciliation",
            "daily transactions",
            "daily takings",
            "daily accounts",
        ],
    },
    Family {
        separated: Some(Evidence {
            event: &[
                "connection",
                "signal",
                "connectivity",
                "internet",
                "network",
            ],
            intent: &[
                "cut off",
                "goes out",
                "goes down",
                "drops",
                "dropped",
                "is down",
                "disconnected",
            ],
        }),
        operation: &["offline", "disconnected mode"],
        questions: &[
            "without internet",
            "without a connection",
            "without a network",
            "without wifi",
            "without wi fi",
            "no internet",
            "lose my connection",
            "lose connection",
            "lost connection",
            "loses connection",
            "connection is lost",
            "lose connectivity",
            "lose signal",
            "connection drops",
            "network goes down",
            "internet goes out",
            "without being online",
            "working offline",
            "operating offline",
            "keep operating during an outage",
        ],
    },
    Family {
        separated: Some(Evidence {
            event: &["guest", "guests", "visitors", "visitor"],
            intent: &[
                "each day",
                "per day",
                "daily limit",
                "daily cap",
                "daily quota",
            ],
        }),
        operation: &["visitor restriction", "visitor limit", "guest limit"],
        questions: &[
            "how many guests",
            "guest limit",
            "visitor quota",
            "guest quota",
            "guests per day",
            "guest requests per day",
        ],
    },
    Family {
        separated: Some(Evidence {
            event: &["alert", "notification", "notice", "reminder", "message"],
            intent: &[
                "retry",
                "second attempt",
                "resent",
                "resend",
                "sent again",
                "another attempt",
            ],
        }),
        operation: &["retry", "redelivery", "resend"],
        questions: &[
            "send it again",
            "send another notification",
            "send another reminder",
            "send a second notice",
            "resend a notification",
            "failed notification",
            "failed delivery",
            "notification fails",
            "reminder fails",
            "notification doesn t go through",
            "message fails",
        ],
    },
    Family {
        separated: Some(Evidence {
            event: &["penalty", "fine", "violation"],
            intent: &["appeal", "challenge", "contest", "dispute", "overturn"],
        }),
        operation: &["appeal", "dispute resolution"],
        questions: &[
            "fight a fine",
            "fight a penalty",
            "challenge a fine",
            "challenge a penalty",
            "contest a violation",
            "dispute a penalty",
            "dispute a fine",
            "ask for a review of",
        ],
    },
    Family {
        separated: Some(Evidence {
            event: &["queue", "waiting list", "in line"],
            intent: &[
                "timed out",
                "time out",
                "wait",
                "longest",
                "kicked out",
                "give up",
            ],
        }),
        operation: &["queue", "waiting list"],
        questions: &[
            "wait in line",
            "stuck in line",
            "stay in line",
            "waiting in line",
            "lose my spot",
            "hold my place",
        ],
    },
    Family {
        separated: Some(Evidence {
            event: &["file", "attachment", "attachments", "upload"],
            intent: &[
                "how big",
                "how large",
                "max size",
                "maximum size",
                "size limit",
            ],
        }),
        operation: &["attachment size", "file size", "upload size"],
        questions: &[
            "largest file",
            "biggest file",
            "big a file",
            "large a file",
            "big can an attachment",
            "big can a file",
            "large can a file",
            "file be to upload",
            "maximum upload size",
        ],
    },
    Family {
        separated: Some(Evidence {
            event: &["upload", "import", "spreadsheet", "batch"],
            intent: &[
                "how many rows",
                "table rows",
                "line limit",
                "row limit",
                "rows per",
                "maximum rows",
            ],
        }),
        operation: &["bulk import", "batch import"],
        questions: &[
            "rows at once",
            "rows in one go",
            "rows can i import",
            "records at once",
            "records in one go",
            "upload in one batch",
            "spreadsheet rows",
            "rows per upload",
            "rows per batch",
            "batch spreadsheet",
        ],
    },
    Family {
        separated: None,
        operation: &["cancellation", "cancel"],
        questions: &[
            "back out of my booking",
            "back out of a reservation",
            "cancel at the last minute",
            "cancel my booking",
            "cancel my reservation",
            "cancel an appointment",
        ],
    },
    Family {
        separated: None,
        operation: &["password reset", "account recovery"],
        questions: &[
            "forgot my password",
            "reset my password",
            "locked out of my account",
        ],
    },
    Family {
        separated: None,
        operation: &["refund", "reimbursement"],
        questions: &[
            "get my money back",
            "get paid back",
            "money back in my account",
        ],
    },
];

// A compact, local inverted index. Never put generated text in evidence,
// in the persistent embedding cache or in a user's outgoing message.
#[derive(Default)]
pub(super) struct Phrases {
    rows: std::collections::HashMap<usize, Vec<usize>>,
}

fn normalize(s: &str) -> String {
    s.split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn matches(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| {
        text.match_indices(p).any(|(i, _)| {
            (i == 0 || text[..i].ends_with(' '))
                && (i + p.len() == text.len() || text[i + p.len()..].starts_with(' '))
        })
    })
}

impl Family {
    fn recognizes(&self, text: &str) -> bool {
        matches(text, self.questions)
            || self
                .separated
                .as_ref()
                .is_some_and(|pair| matches(text, pair.event) && matches(text, pair.intent))
    }
}

impl Phrases {
    pub fn add(&mut self, row: usize, hints: &Hints) {
        let Some(primary) = hints.names.action.first() else {
            return;
        };
        let Some(confirmed) = &hints.names.confirmed else {
            return;
        };
        if !confirmed.iter().any(|t| hints.anchors.contains(t)) {
            return;
        }
        let name = normalize(primary);
        for (i, family) in FAMILIES.iter().enumerate() {
            if matches(&name, family.operation) {
                self.rows.entry(i).or_default().push(row);
            }
        }
    }

    pub fn find(&self, query: &str) -> impl Iterator<Item = usize> {
        let text = normalize(query);
        // Multiple spoken intents are not independent corroboration.
        // Never let iteration order break a tie between them.
        let mut matched = self
            .rows
            .iter()
            .filter(|(i, _)| FAMILIES[**i].recognizes(&text));
        let rows = matched
            .next()
            .filter(|_| matched.next().is_none())
            .map(|(_, rows)| rows);
        rows.into_iter().flatten().copied()
    }
}
