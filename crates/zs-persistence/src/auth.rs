use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zs_core::{AccountId, CoreError, CoreResult, SessionId};

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedSessionClaims {
    pub session_id: SessionId,
    pub account_id: AccountId,
    pub username: String,
    pub issued_at: i64,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferTicketClaims {
    pub ticket_id: Uuid,
    pub account_id: AccountId,
    pub from_server_id: String,
    pub to_server_id: String,
    pub expires_at: i64,
}

#[derive(Clone)]
pub struct TokenAuthority {
    secret: Vec<u8>,
}

impl TokenAuthority {
    pub fn from_env_or_random(env_var_name: &str) -> Self {
        if let Ok(val) = std::env::var(env_var_name) {
            if val.len() >= 16 {
                return Self {
                    secret: val.into_bytes(),
                };
            }
        }
        let mut bytes = vec![0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        tracing::warn!(
            "env var `{}` not set; generated ephemeral in-memory signing key",
            env_var_name
        );
        Self { secret: bytes }
    }

    pub fn issue_session_token(
        &self,
        session_id: SessionId,
        account_id: AccountId,
        username: &str,
        ttl_secs: u64,
    ) -> CoreResult<(String, DateTime<Utc>)> {
        let now = Utc::now();
        let expires_at = now + Duration::seconds(ttl_secs as i64);
        let claims = SignedSessionClaims {
            session_id,
            account_id,
            username: username.to_string(),
            issued_at: now.timestamp(),
            expires_at: expires_at.timestamp(),
        };
        let token = self.sign_json(&claims)?;
        Ok((token, expires_at))
    }

    pub fn verify_session_token(&self, token: &str) -> CoreResult<SignedSessionClaims> {
        let claims: SignedSessionClaims = self.verify_json(token)?;
        if claims.expires_at <= Utc::now().timestamp() {
            return Err(CoreError::Unauthorized("session token expired".into()));
        }
        Ok(claims)
    }

    pub fn issue_transfer_ticket(
        &self,
        ticket_id: Uuid,
        account_id: AccountId,
        from_server_id: &str,
        to_server_id: &str,
        ttl_secs: u64,
    ) -> CoreResult<(String, DateTime<Utc>)> {
        let expires_at = Utc::now() + Duration::seconds(ttl_secs as i64);
        let claims = TransferTicketClaims {
            ticket_id,
            account_id,
            from_server_id: from_server_id.to_string(),
            to_server_id: to_server_id.to_string(),
            expires_at: expires_at.timestamp(),
        };
        let token = self.sign_json(&claims)?;
        Ok((token, expires_at))
    }

    pub fn verify_transfer_ticket(&self, token: &str) -> CoreResult<TransferTicketClaims> {
        let claims: TransferTicketClaims = self.verify_json(token)?;
        if claims.expires_at <= Utc::now().timestamp() {
            return Err(CoreError::Unauthorized("transfer ticket expired".into()));
        }
        Ok(claims)
    }

    fn sign_json<T: Serialize>(&self, payload: &T) -> CoreResult<String> {
        let json = serde_json::to_vec(payload)
            .map_err(|e| CoreError::Internal(format!("token serialize error: {e}")))?;
        let payload_hex = hex::encode(&json);
        let mut mac = HmacSha256::new_from_slice(&self.secret)
            .map_err(|e| CoreError::Internal(format!("hmac init error: {e}")))?;
        mac.update(payload_hex.as_bytes());
        let sig_hex = hex::encode(mac.finalize().into_bytes());
        Ok(format!("{payload_hex}.{sig_hex}"))
    }

    fn verify_json<T: serde::de::DeserializeOwned>(&self, token: &str) -> CoreResult<T> {
        let (payload_hex, sig_hex) = token
            .split_once('.')
            .ok_or_else(|| CoreError::Unauthorized("malformed token".into()))?;
        let sig_bytes = hex::decode(sig_hex)
            .map_err(|_| CoreError::Unauthorized("invalid token signature encoding".into()))?;
        let mut mac = HmacSha256::new_from_slice(&self.secret)
            .map_err(|e| CoreError::Internal(format!("hmac init error: {e}")))?;
        mac.update(payload_hex.as_bytes());
        mac.verify_slice(&sig_bytes)
            .map_err(|_| CoreError::Unauthorized("invalid token signature".into()))?;
        let payload_bytes = hex::decode(payload_hex)
            .map_err(|_| CoreError::Unauthorized("invalid token payload encoding".into()))?;
        serde_json::from_slice(&payload_bytes)
            .map_err(|_| CoreError::Unauthorized("invalid token claims".into()))
    }
}

pub fn hash_password(password: &str) -> CoreResult<String> {
    if password.len() < 8 {
        return Err(CoreError::Validation(
            "password must be at least 8 characters".into(),
        ));
    }
    let salt = SaltString::generate(&mut OsRng);
    let argon2 = Argon2::default();
    argon2
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| CoreError::Internal(format!("password hashing failed: {e}")))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_and_token_roundtrip() {
        let hash = hash_password("Quarantine#2026").expect("hash");
        assert!(verify_password("Quarantine#2026", &hash));
        assert!(!verify_password("wrong", &hash));

        let auth = TokenAuthority::from_env_or_random("NON_EXISTENT_TEST_SECRET");
        let sid = Uuid::new_v4();
        let aid = Uuid::new_v4();
        let (tok, _) = auth
            .issue_session_token(sid, aid, "Vanguard01", 600)
            .unwrap();
        let verified = auth.verify_session_token(&tok).unwrap();
        assert_eq!(verified.account_id, aid);
        assert_eq!(verified.username, "Vanguard01");
    }
}
