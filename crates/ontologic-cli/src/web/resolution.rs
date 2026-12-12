use std::fmt::Write as _;

use ontologic_core::{
    backend::{Conflict, ConflictKind, ConflictTarget},
    model::{Basis, Candidate, Fact, IndividualId, Literal, Source, Term},
};

const PAGE: &str = include_str!("../../web/resolution.html");

pub(super) fn page(open: &[Conflict], resolved: &[Conflict]) -> String {
    PAGE.replace(
        "<!-- queue -->",
        &format!(
            "{}{}",
            queue("未解決", open, "未解決の衝突はありません。"),
            queue("解決済み", resolved, "解決済みの衝突はありません。"),
        ),
    )
}

fn queue(title: &str, conflicts: &[Conflict], empty: &str) -> String {
    let mut html = format!("<section><h2>{title}（{}）</h2>", conflicts.len());
    if conflicts.is_empty() {
        let _ = write!(html, "<p role=\"status\">{empty}</p>");
    }
    for conflict in conflicts {
        let kind = match &conflict.kind {
            ConflictKind::Identity => "名寄せ".into(),
            ConflictKind::TypeMismatch => "型の不適合".into(),
            ConflictKind::SourceContradiction => "出典の矛盾".into(),
            ConflictKind::Other(name) => escape(name),
        };
        let target = match &conflict.target {
            ConflictTarget::Individual(id) => individual(id),
            ConflictTarget::Fact(iri) | ConflictTarget::Type(iri) => escape(iri.as_str()),
            ConflictTarget::Link(id) => format!("接続 {}", id.0),
        };
        let _ = write!(
            html,
            "<details id=\"conflict-{}\"><summary>{kind} <code>衝突 {}</code> · {target}</summary>",
            conflict.id.0, conflict.id.0
        );
        html.push_str("<h3>候補</h3>");
        if conflict.candidates.is_empty() {
            html.push_str("<p>記録なし</p>");
        } else {
            html.push_str("<ul>");
            for candidate in &conflict.candidates {
                let _ = write!(html, "<li>{}</li>", describe(candidate));
            }
            html.push_str("</ul>");
        }
        if let Some(id) = conflict.pending_proposal {
            let _ = write!(html, "<p class=\"proposal\">提案 {}</p>", id.0);
        }

        html.push_str("<h3>根拠</h3>");
        if conflict.basis.is_empty() {
            html.push_str("<p>記録なし</p>");
        } else {
            html.push_str("<ul>");
            for entry in &conflict.basis {
                let _ = write!(html, "<li>{}</li>", basis(entry));
            }
            html.push_str("</ul>");
        }

        if let Some(resolution) = &conflict.resolution {
            let proposer = resolution
                .proposed_by
                .as_ref()
                .map_or_else(|| "記録なし".into(), |actor| escape(actor.as_str()));
            let _ = write!(
                html,
                "<h3>解決記録</h3><dl><dt>解いた人</dt><dd>{}</dd><dt>提案者</dt><dd>{proposer}</dd><dt>日時（UNIX 秒）</dt><dd>{}</dd><dt>判断の根拠</dt><dd>{}</dd></dl>",
                escape(resolution.resolved_by.as_str()),
                resolution.at,
                basis(&resolution.basis)
            );
        }
        html.push_str("</details>");
    }
    html.push_str("</section>");
    html
}

fn describe(candidate: &Candidate) -> String {
    match candidate {
        Candidate::AddFact(value) => format!("事実の追加 · {}", fact(value)),
        Candidate::Retract { key, basis } => {
            format!("事実の取り消し · {} · {}", fact(key.fact()), source(basis))
        }
        Candidate::ChangeType(change) => format!(
            "型の変更 · {} · 追加 {} 件、取り消し {} 件 · {}",
            escape(change.type_id.as_str()),
            change.add.len(),
            change.retract.len(),
            source(&change.basis)
        ),
        Candidate::ClaimIdentity { a, b, basis: entry } => format!(
            "同一と接続する · {} ⇔ {} · {}",
            individual(a),
            individual(b),
            basis(entry)
        ),
        Candidate::RevokeIdentity { link, basis: entry } => {
            format!("接続 {} を取り消す · {}", link.0, basis(entry))
        }
        Candidate::Split(spec) => format!(
            "個体の分解 · {} · {} 個体 · {}",
            individual(&spec.individual),
            spec.parts.len(),
            basis(&spec.basis)
        ),
        Candidate::SplitType(spec) => format!(
            "型の分解 · {} · {} 型 · {}",
            escape(spec.ty.as_str()),
            spec.parts.len(),
            basis(&spec.basis)
        ),
    }
}

fn individual(id: &IndividualId) -> String {
    format!("{}.{}", escape(id.namespace().as_str()), escape(id.local()))
}

fn fact(fact: &Fact) -> String {
    let value = match fact.object() {
        Term::Iri(iri) => escape(iri.as_str()),
        Term::Literal(Literal::Plain(value)) => escape(value),
        Term::Literal(Literal::Lang { value, lang }) => {
            format!("{} ({})", escape(value), escape(lang))
        }
        Term::Literal(Literal::Typed { value, datatype }) => {
            format!("{} ({})", escape(value), escape(datatype.as_str()))
        }
        Term::NoRecord => "記録なし".into(),
    };
    format!(
        "{} · {} · {value} · {}",
        escape(fact.subject().as_str()),
        escape(fact.predicate().as_str()),
        source(fact.source())
    )
}

fn basis(entry: &Basis) -> String {
    match entry {
        Basis::Statement(statement) => escape(statement),
        Basis::Source(entry) => source(entry),
    }
}

fn source(source: &Source) -> String {
    let id = source.record().as_str();
    let mut path = String::new();
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'~') {
            path.push(char::from(byte));
        } else {
            let _ = write!(path, "%{byte:02X}");
        }
    }
    format!(
        "<a href=\"/records/{path}\">{} · {}</a>",
        escape(id),
        escape(source.location().as_str())
    )
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
