use crate::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub enum JobRequest {
    Import {
        selection: ImportSelection,
    },
    Encode {
        recipe: RecipeId,
    },
    Publish {
        account: AccountId,
        snapshot: Box<Playlist>,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub enum JobState {
    Queued,
    Running { phase: JobPhase },
    Retry { at: u64, failure: Failure },
    WaitingForAuthentication,
    Conflict { remote: serde_json::Value },
    Reconciling,
    Completed { output: JobOutput },
    Failed { failure: Failure },
    Cancelled,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub enum JobPhase {
    Acquiring,
    Analyzing,
    Encoding,
    Uploading {
        recipe: RecipeId,
        upload: Option<UploadId>,
        /// How far the whole publication has come, over every track it sends.
        #[serde(default)]
        progress: Option<SendProgress>,
    },
    Ingesting {
        recipe: RecipeId,
        upload: UploadId,
        /// Conversion progress Yoto reports for this track, from 0 to 100.
        #[serde(default)]
        percent: Option<u8>,
        /// How far the whole publication has come, over every track it sends.
        #[serde(default)]
        progress: Option<SendProgress>,
    },
    Committing,
    Verifying {
        card: CardId,
    },
}
/// Where a publication stands over all the tracks it sends to Yoto: a media cut into
/// parts sends one track per part, and the parts upload and convert at the same time, so
/// a parent sees one count and one percentage rather than each part starting over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SendProgress {
    /// Tracks Yoto has received and converted.
    pub done: u32,
    /// Tracks the publication sends, those Yoto already had included.
    pub total: u32,
    /// Overall progress from 0 to 100: every track weighs the same, and each one moves
    /// from its upload through Yoto's conversion.
    pub percent: u8,
}
impl JobPhase {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Acquiring => "Lecture du fichier",
            Self::Analyzing => "Analyse de l’audio",
            Self::Encoding => "Préparation de l’audio",
            Self::Uploading { .. } => "Envoi de l’audio à Yoto",
            Self::Ingesting { .. } => "Traitement par Yoto",
            Self::Committing => "Enregistrement de la playlist",
            Self::Verifying { .. } => "Vérification finale",
        }
    }
}
impl JobState {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Queued => "En attente",
            Self::Running { phase } => phase.label(),
            Self::Retry { .. } => "Nouvel essai automatique prévu",
            Self::WaitingForAuthentication => "Connexion au compte Yoto requise",
            Self::Conflict { .. } => "Modifiée aussi sur Yoto · à vérifier",
            Self::Reconciling => "Résultat à vérifier auprès de Yoto",
            Self::Completed { .. } => "Terminé",
            Self::Failed { .. } => "Échec",
            Self::Cancelled => "Annulé",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub enum JobOutput {
    Imported { media: MediaId },
    Encoded { asset: AssetId },
    Published { card: CardId, revision: Revision },
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Job {
    pub id: JobId,
    pub request: JobRequest,
    pub state: JobState,
    pub attempts: u32,
    pub created: u64,
    pub checkpoint: Option<JobPhase>,
    /// Removed from the activity list by the user. The task stays recorded, so a
    /// publication keeps its history; only finished, failed or cancelled tasks are dismissed.
    #[serde(default)]
    pub dismissed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PublicationMapping {
    pub account: AccountId,
    pub recipe: RecipeId,
    pub digest: LocalSha256,
    pub media: YotoMediaId,
    pub info: AudioInfo,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PublicationBinding {
    pub account: AccountId,
    pub playlist: PlaylistId,
    pub card: CardId,
    pub revision: Revision,
    pub document: serde_json::Value,
}
/// Durable intent for the remote-authoritative UI. Proposed changes live in the
/// publication journal; the confirmed catalogue is changed only with its receipt.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub enum CloudPlaylistWrite {
    Create,
    Update { expected: Revision },
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Account {
    pub id: AccountId,
    pub label: String,
    pub scopes: Vec<Scope>,
}

/// Independently refreshed Yoto collections, scoped to the active account.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub enum RemoteCollection {
    Playlists,
    Devices,
    Groups,
    Icons,
}
impl RemoteCollection {
    pub const ALL: &[Self] = &[Self::Playlists, Self::Devices, Self::Groups, Self::Icons];
    pub fn label(self) -> &'static str {
        match self {
            Self::Playlists => "Playlists Yoto",
            Self::Devices => "Lecteurs",
            Self::Groups => "Groupes",
            Self::Icons => "Icônes",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub enum RemoteSyncState {
    Syncing,
    Ready { synced: u64 },
    Failed { failure: Failure },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub enum MediaSyncState {
    LocalOnly,
    Uploading { job: JobId },
    Uploaded { media: YotoMediaId },
    Verify { job: JobId },
    Failed { job: JobId, failure: Failure },
}
impl MediaSyncState {
    /// Index the latest publication once per recipe, then prefer confirmed media mappings.
    pub fn project_all(
        account: &AccountId,
        mappings: &[PublicationMapping],
        jobs: &[Job],
    ) -> std::collections::BTreeMap<RecipeId, Self> {
        let mut states = std::collections::BTreeMap::new();
        for job in jobs {
            if let JobRequest::Publish {
                account: a,
                snapshot,
            } = &job.request
            {
                if a != account {
                    continue;
                }
                let state = match &job.state {
                    JobState::Queued
                    | JobState::Running { .. }
                    | JobState::Retry { .. }
                    | JobState::WaitingForAuthentication => Self::Uploading { job: job.id },
                    JobState::Reconciling | JobState::Conflict { .. } => {
                        Self::Verify { job: job.id }
                    }
                    JobState::Failed { failure } => Self::Failed {
                        job: job.id,
                        failure: failure.clone(),
                    },
                    JobState::Completed { .. } | JobState::Cancelled => Self::LocalOnly,
                };
                for track in snapshot.chapters.iter().flat_map(|c| &c.tracks) {
                    if let TrackMedia::Local { recipe, .. } = &track.media {
                        states.insert(*recipe, state.clone());
                    }
                }
            }
        }
        for mapping in mappings.iter().filter(|m| &m.account == account) {
            states.insert(
                mapping.recipe,
                Self::Uploaded {
                    media: mapping.media.clone(),
                },
            );
        }
        states
    }
    pub fn project(
        account: &AccountId,
        recipe: RecipeId,
        mappings: &[PublicationMapping],
        jobs: &[Job],
    ) -> Self {
        if let Some(m) = mappings
            .iter()
            .find(|m| &m.account == account && m.recipe == recipe)
        {
            return Self::Uploaded {
                media: m.media.clone(),
            };
        }
        if let Some(job) =
            jobs.iter().rev().find(|j| match &j.request {
                JobRequest::Publish {
                    account: a,
                    snapshot,
                } => {
                    a == account
                        && snapshot.chapters.iter().flat_map(|c| &c.tracks).any(
                            |t| matches!(&t.media,TrackMedia::Local{recipe:r,..} if *r==recipe),
                        )
                }
                JobRequest::Import { .. } | JobRequest::Encode { .. } => false,
            })
        {
            return match &job.state {
                JobState::Queued
                | JobState::Running { .. }
                | JobState::Retry { .. }
                | JobState::WaitingForAuthentication => Self::Uploading { job: job.id },
                JobState::Reconciling | JobState::Conflict { .. } => Self::Verify { job: job.id },
                JobState::Failed { failure } => Self::Failed {
                    job: job.id,
                    failure: failure.clone(),
                },
                JobState::Completed { .. } | JobState::Cancelled => Self::LocalOnly,
            };
        }
        Self::LocalOnly
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::LocalOnly => "Local uniquement",
            Self::Uploading { .. } => "Envoi en cours",
            Self::Uploaded { .. } => "Envoyé sur Yoto",
            Self::Verify { .. } => "À vérifier",
            Self::Failed { .. } => "Échec d’envoi",
        }
    }
}

/// Durable remote effect, independent of the job's presentation state and last phase.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub enum PublicationOutcome {
    Prepared,
    Possible,
    Accepted { card: CardId },
    Confirmed { card: CardId, revision: Revision },
    Rejected,
}
impl PublicationOutcome {
    pub fn uncertain(&self) -> bool {
        match self {
            Self::Possible | Self::Accepted { .. } => true,
            Self::Prepared | Self::Confirmed { .. } | Self::Rejected => false,
        }
    }
    pub fn card(&self) -> Option<&CardId> {
        match self {
            Self::Accepted { card } | Self::Confirmed { card, .. } => Some(card),
            Self::Prepared | Self::Possible | Self::Rejected => None,
        }
    }
}
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PendingPublication {
    pub job: JobId,
    pub account: AccountId,
    pub document: serde_json::Value,
    pub outcome: PublicationOutcome,
}
impl<'de> Deserialize<'de> for PendingPublication {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Stored {
            job: JobId,
            account: AccountId,
            document: serde_json::Value,
            #[serde(default)]
            outcome: Option<PublicationOutcome>,
            #[serde(default)]
            card: Option<CardId>,
        }
        let stored = Stored::deserialize(deserializer)?;
        // Older receipts had only a card/phase. Unproven effects remain conservative.
        let outcome = stored.outcome.unwrap_or(match stored.card {
            Some(card) => PublicationOutcome::Accepted { card },
            None => PublicationOutcome::Possible,
        });
        Ok(Self {
            job: stored.job,
            account: stored.account,
            document: stored.document,
            outcome,
        })
    }
}
