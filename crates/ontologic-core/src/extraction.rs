//! 登録済みの記録から語彙候補を抽出し、出典を確認して提案する。

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::backend::Backend;
use crate::model::{
    Actor, Candidate, Fact, IndividualId, Iri, ProposalId, RecordId, Source, Term, TypeChange,
    TypeId,
};
use crate::record_readers::RecordReaders;
use crate::{Error, Store};

static NEXT_RUN: AtomicU64 = AtomicU64::new(0);

/// 抽出器に渡す本文。記録 ID と出所は呼び出し側に留める。
pub struct ExtractionInput {
    pub fragments: Vec<Fragment>,
}

pub struct Fragment {
    pub id: String,
    pub text: String,
}

pub trait VocabularyExtractor: Sync {
    /// # Errors
    /// 接続に失敗したか、応答全体を解釈できない場合。
    fn extract(
        &self,
        input: &ExtractionInput,
    ) -> impl Future<Output = Result<Vec<RawCandidate>, ExtractionError>> + Send;
}

/// 抽出器から返すエラー。応答本文や接続情報を保持しない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractionError {
    Connection,
    InvalidResponse,
}

impl fmt::Display for ExtractionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Connection => "抽出器との接続に失敗しました",
            Self::InvalidResponse => "抽出器の応答を解釈できませんでした",
        })
    }
}

impl std::error::Error for ExtractionError {}

pub struct RawCandidate {
    pub vocabulary: Vocabulary,
    pub evidence: Option<Evidence>,
}

pub struct Evidence {
    pub fragment_id: String,
    pub quote: String,
}

/// 出典の検証後に提案へ変換する語彙。抽出器は追加の候補を返す。
pub enum Vocabulary {
    Type {
        id: TypeId,
        predicate: Iri,
        object: Term,
    },
    Individual {
        id: IndividualId,
        predicate: Iri,
        object: Term,
    },
    Relation {
        subject: Iri,
        predicate: Iri,
        object: Term,
    },
}

impl Vocabulary {
    fn into_candidate(self, source: Source) -> Candidate {
        match self {
            Self::Type {
                id,
                predicate,
                object,
            } => Candidate::ChangeType(TypeChange {
                add: vec![Fact::new(id.iri(), predicate, object, source.clone())],
                type_id: id,
                retract: Vec::new(),
                basis: source,
            }),
            Self::Individual {
                id,
                predicate,
                object,
            } => Candidate::AddFact(Fact::new(id.iri(), predicate, object, source)),
            Self::Relation {
                subject,
                predicate,
                object,
            } => Candidate::AddFact(Fact::new(subject, predicate, object, source)),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ExtractionReport {
    pub proposals: Vec<ProposalId>,
    pub rejected: usize,
}

#[derive(Debug)]
pub enum ExtractError {
    Store(Error),
    UnsupportedRecord(RecordId),
    UnreadableRecord(RecordId),
    Extractor(ExtractionError),
    /// 登録を中断した。report には登録済みの提案と出典不備の件数が入る。
    Publish {
        error: Error,
        report: ExtractionReport,
    },
}

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) | Self::Publish { error, .. } => fmt::Display::fmt(error, f),
            Self::UnsupportedRecord(id) => {
                write!(f, "記録 {} の形式に対応していません", id.as_str())
            }
            Self::UnreadableRecord(id) => write!(f, "記録 {} を解釈できませんでした", id.as_str()),
            Self::Extractor(error) => fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for ExtractError {}

/// 利用者が選んだ記録を抽出器に渡し、出典を確認できた候補を個別に提案する。
/// 元の出所に対応するリーダーがなければ、同じ記録 ID の登録済みパスを辞書順に調べる。
/// `agent_id` には抽出器のプロバイダとモデルを識別できる値を指定する。
///
/// # Errors
/// 記録を読めないとき、抽出器が失敗したとき、またはストアの操作に失敗したとき。
pub async fn extract_and_propose<B: Backend>(
    store: &Store<B>,
    readers: &RecordReaders,
    records: &[RecordId],
    extractor: &impl VocabularyExtractor,
    agent_id: &str,
) -> Result<ExtractionReport, ExtractError> {
    let agent = Actor::agent(agent_id).map_err(|error| ExtractError::Store(error.into()))?;
    let run = NEXT_RUN.fetch_add(1, Ordering::Relaxed);
    let mut input = ExtractionInput {
        fragments: Vec::new(),
    };
    let mut origins = HashMap::new();
    let mut seen = HashSet::new();
    let mut registered_origins = None;
    for id in records.iter().filter(|id| seen.insert(*id)) {
        let record = store.record(id).await.map_err(ExtractError::Store)?;
        let reader = match readers.reader_for(Path::new(&record.origin)) {
            Some(reader) => reader,
            None => {
                if registered_origins.is_none() {
                    let mut paths = store.record_origins().await.map_err(ExtractError::Store)?;
                    paths.sort_unstable_by(|(_, a), (_, b)| a.cmp(b));
                    registered_origins = Some(paths);
                }
                registered_origins
                    .iter()
                    .flatten()
                    .filter(|(record_id, _)| record_id == id)
                    .find_map(|(_, path)| readers.reader_for(Path::new(path)))
                    .ok_or_else(|| ExtractError::UnsupportedRecord(id.clone()))?
            }
        };
        let parts = reader
            .read(&record.body)
            .map_err(|_| ExtractError::UnreadableRecord(id.clone()))?;
        for part in parts {
            let fragment_id = format!("{run}-{}", input.fragments.len());
            origins.insert(
                fragment_id.clone(),
                (input.fragments.len(), id, part.location),
            );
            input.fragments.push(Fragment {
                id: fragment_id,
                text: part.text,
            });
        }
    }
    let mut report = ExtractionReport::default();
    if input.fragments.is_empty() {
        return Ok(report);
    }

    let raw = extractor
        .extract(&input)
        .await
        .map_err(ExtractError::Extractor)?;
    let mut candidates = Vec::new();
    for candidate in raw {
        let Some(evidence) = candidate.evidence else {
            report.rejected += 1;
            continue;
        };
        let Some((index, record, location)) = origins.get(&evidence.fragment_id) else {
            report.rejected += 1;
            continue;
        };
        if !unique_quote(&input.fragments[*index].text, &evidence.quote) {
            report.rejected += 1;
            continue;
        }
        let source = store
            .source(record, location.clone())
            .await
            .map_err(ExtractError::Store)?;
        candidates.push(candidate.vocabulary.into_candidate(source));
    }

    for candidate in candidates {
        match store.propose(&agent, vec![candidate]).await {
            Ok(id) => report.proposals.push(id),
            Err(error) => return Err(ExtractError::Publish { error, report }),
        }
    }
    Ok(report)
}

fn unique_quote(text: &str, quote: &str) -> bool {
    if quote.trim().is_empty() {
        return false;
    }
    let Some(start) = text.find(quote) else {
        return false;
    };
    // 引用が重なる場合も数えるため、最初の一致の先頭から 1 文字だけ進める。
    let next = start + text[start..].chars().next().map_or(0, char::len_utf8);
    !text[next..].contains(quote)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{FactQuery, NewRecord, ProposalState};
    use crate::conformance::block_on;
    use crate::model::{Literal, Namespace};

    struct Fake;

    impl VocabularyExtractor for Fake {
        async fn extract(
            &self,
            input: &ExtractionInput,
        ) -> Result<Vec<RawCandidate>, ExtractionError> {
            assert_eq!(input.fragments.len(), 3);
            assert_eq!(input.fragments[0].text, "型は計画");
            assert_eq!(input.fragments[1].text, "個体は計画A");
            assert_eq!(input.fragments[2].text, "aaa");
            let invalid = |_| ExtractionError::InvalidResponse;
            let predicate = Iri::new("urn:example:label").map_err(invalid)?;
            let object = Term::Literal(Literal::Plain("計画".into()));
            let individual =
                IndividualId::new(Namespace::new("example").map_err(invalid)?, "plan-a")
                    .map_err(invalid)?;
            let evidence = |index: usize, quote: &str| {
                Some(Evidence {
                    fragment_id: input.fragments[index].id.clone(),
                    quote: quote.into(),
                })
            };
            let relation = |evidence| RawCandidate {
                vocabulary: Vocabulary::Relation {
                    subject: individual.iri(),
                    predicate: predicate.clone(),
                    object: object.clone(),
                },
                evidence,
            };
            Ok(vec![
                RawCandidate {
                    vocabulary: Vocabulary::Type {
                        id: TypeId::new("plan").map_err(invalid)?,
                        predicate: predicate.clone(),
                        object: object.clone(),
                    },
                    evidence: evidence(0, "計画"),
                },
                RawCandidate {
                    vocabulary: Vocabulary::Individual {
                        id: individual.clone(),
                        predicate: predicate.clone(),
                        object: object.clone(),
                    },
                    evidence: evidence(1, "計画A"),
                },
                relation(evidence(2, "aaa")),
                relation(None),
                relation(Some(Evidence {
                    fragment_id: "unknown".into(),
                    quote: "計画".into(),
                })),
                relation(evidence(0, "議事録")),
                relation(evidence(0, "")),
                relation(evidence(2, "aa")),
            ])
        }
    }

    struct Failed;

    impl VocabularyExtractor for Failed {
        async fn extract(&self, _: &ExtractionInput) -> Result<Vec<RawCandidate>, ExtractionError> {
            Err(ExtractionError::Connection)
        }
    }

    #[test]
    fn extraction_uses_a_supported_path_registered_for_the_same_record()
    -> Result<(), Box<dyn std::error::Error>> {
        block_on(async {
            let store = Store::in_memory()?;
            let body = "型は計画\n個体は計画A\naaa".as_bytes().to_vec();
            let record = store
                .register_record(NewRecord {
                    body: body.clone(),
                    origin: "memo".into(),
                    content_hash: "memo-record".into(),
                })
                .await?;
            let alias = store
                .register_record(NewRecord {
                    body,
                    origin: "memo.txt".into(),
                    content_hash: "memo-record".into(),
                })
                .await?;
            assert_eq!(alias, record);
            assert_eq!(store.record(&record).await?.origin, "memo");

            let report = extract_and_propose(
                &store,
                &RecordReaders::default(),
                &[record],
                &Fake,
                "fake/model",
            )
            .await?;
            assert_eq!(report.proposals.len(), 3);
            assert_eq!(report.rejected, 5);
            Ok(())
        })
    }

    #[test]
    fn only_candidates_with_unique_evidence_enter_the_proposal_layer()
    -> Result<(), Box<dyn std::error::Error>> {
        block_on(async {
            let store = Store::in_memory()?;
            let record = store
                .register_record(NewRecord {
                    body: "型は計画\n個体は計画A\naaa".as_bytes().to_vec(),
                    origin: "example.txt".into(),
                    content_hash: "example-record".into(),
                })
                .await?;
            let readers = RecordReaders::default();
            let version = store.version().await?;

            let report = extract_and_propose(
                &store,
                &readers,
                &[record.clone(), record.clone()],
                &Fake,
                "fake/model",
            )
            .await?;
            assert_eq!(report.rejected, 5);
            assert_eq!(report.proposals.len(), 3);

            let proposals = store.proposals(ProposalState::Open).await?;
            assert_eq!(proposals.len(), 3);
            for (id, location) in report.proposals.iter().zip(["L1", "L2", "L3"]) {
                let proposal = proposals
                    .iter()
                    .find(|proposal| proposal.id == *id)
                    .ok_or("提案を取得できません")?;
                assert_eq!(proposal.proposed_by.as_str(), "fake/model");
                let source = match proposal.candidates.as_slice() {
                    [Candidate::ChangeType(change)] => change.add[0].source(),
                    [Candidate::AddFact(fact)] => fact.source(),
                    _ => return Err("提案の候補が想定と異なります".into()),
                };
                assert_eq!(source.record(), &record);
                assert_eq!(source.location().as_str(), location);
            }

            let failed =
                extract_and_propose(&store, &readers, &[record], &Failed, "fake/model").await;
            assert!(matches!(
                failed,
                Err(ExtractError::Extractor(ExtractionError::Connection))
            ));
            assert_eq!(store.proposals(ProposalState::Open).await?, proposals);
            assert_eq!(store.version().await?, version);
            assert!(store.facts(&FactQuery::default(), None).await?.is_empty());
            Ok(())
        })
    }
}
