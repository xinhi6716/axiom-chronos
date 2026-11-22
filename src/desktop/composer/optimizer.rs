use crate::{
    desktop::{
        i18n::Lang,
        ux::seams::{Proposal, ProposalLang},
    },
};

pub(in crate::desktop) enum OptimizerState {
    Idle,
    Running,
    Proposed {
        original: String,
        proposal: Proposal,
        answers: Vec<String>,
    },
    Failed {
        original: String,
        timeout: bool,
        message: String,
    },
}

pub(in crate::desktop) fn compose(
    original: &str,
    p: &Proposal,
    answers: &[String],
    lang: Lang,
) -> String {
    let labels = match lang {
        Lang::En => [
            "Goal",
            "Scope",
            "Limits",
            "Acceptance",
            "Answered ambiguities",
            "Original wish",
        ],
        Lang::ZhTw => ["目標", "範圍", "限制", "驗收", "已回答的疑問", "原始願望"],
    };
    let answered = answers
        .iter()
        .enumerate()
        .map(|(i, a)| match p.ambiguities.get(i) {
            Some(q) => format!("{q}\n{a}"),
            None => a.clone(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{}\n{}\n\n{}\n{}\n\n{}\n{}\n\n{}\n{}\n\n{}\n{}\n\n{}\n{}",
        labels[0],
        p.goal,
        labels[1],
        p.scope,
        labels[2],
        p.limits,
        labels[3],
        p.acceptance,
        labels[4],
        answered,
        labels[5],
        original
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum DiffKind {
    Same,
    Added,
    Removed,
}

pub(in crate::desktop) fn diff(original: &str, proposed: &str) -> Vec<(DiffKind, String)> {
    let a: Vec<_> = original.lines().collect();
    let b: Vec<_> = proposed.lines().collect();
    let mut lcs = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                1 + lcs[i + 1][j + 1]
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push((DiffKind::Same, a[i].to_owned()));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || lcs[i + 1][j] >= lcs[i][j + 1]) {
            out.push((DiffKind::Removed, a[i].to_owned()));
            i += 1;
        } else {
            out.push((DiffKind::Added, b[j].to_owned()));
            j += 1;
        }
    }
    out
}

impl From<Lang> for ProposalLang {
    fn from(lang: Lang) -> Self {
        match lang {
            Lang::ZhTw => Self::ZhTw,
            Lang::En => Self::En,
        }
    }
}
