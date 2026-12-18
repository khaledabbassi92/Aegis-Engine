use serde::{Deserialize, Serialize};
use zs_commands::CommandOutput;
use zs_core::Vec3;
use zs_progression::{PlayerCard, XpAwardOutcome};
use zs_zombie::{CombatHitOutcome, WorldSnapshot};

pub const PROTOCOL_VERSION: u16 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Authenticate {
        token: String,
        client_version: u16,
    },
    MoveIntent {
        pos: Vec3,
        aim_dir: Vec3,
        seq: u64,
    },
    FireIntent {
        weapon_id: String,
        aim_dir: Vec3,
        target_entity_id: u64,
        claim_headshot: bool,
        seq: u64,
        nonce: String,
    },
    Chat {
        message: String,
    },
    Command {
        raw: String,
    },
    Autocomplete {
        prefix: String,
    },
    RequestTransfer {
        target_server_id: String,
    },
    Ping {
        ts_ms: u64,
    },
}

// `Authenticated` carries a full player card; boxing it would change nothing on the wire but
// would ripple through every construction site, and these messages are short-lived.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Authenticated {
        card: PlayerCard,
        server_id: String,
        tick_rate_hz: u32,
        resumed_session: bool,
    },
    WorldSnapshot(WorldSnapshot),
    CombatResult {
        hit: CombatHitOutcome,
        xp: Option<XpAwardOutcome>,
    },
    ChatBroadcast {
        sender_name: String,
        primary_tag: Option<String>,
        staff_tag: Option<String>,
        message: String,
    },
    Announcement {
        actor: String,
        message: String,
    },
    HiveAlert {
        wave: u32,
        event: Option<String>,
        warnings: Vec<String>,
    },
    CommandResult(CommandOutput),
    AutocompleteSuggestions {
        suggestions: Vec<String>,
    },
    TransferTicket {
        to_server_id: String,
        endpoint: String,
        ticket: String,
    },
    Kicked {
        reason: String,
    },
    Error {
        message: String,
    },
    Pong {
        ts_ms: u64,
    },
}
