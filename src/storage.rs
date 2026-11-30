use crate::config::security::{
    Argon2IdError, EncryptionError, HMACError, encrypt_email, hash_password, sign_email,
    verify_password,
};
use crate::motor::MoveRecord;
use sqlx::{PgPool, Row};

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("Datos inválidos: {0}")]
    Invalid(&'static str),

    #[error("El correo ya está registrado")]
    EmailTaken,

    #[error("Credenciales inválidas")]
    InvalidCredentials,

    #[error(transparent)]
    SQLx(#[from] sqlx::Error),

    #[error(transparent)]
    AES(#[from] EncryptionError),

    #[error(transparent)]
    Argon(#[from] Argon2IdError),

    #[error(transparent)]
    HMAC(#[from] HMACError),
}

/// Fila de la tabla `motor` lista para mostrarse en la TUI.
pub struct MotorRow {
    pub created: String,
    pub kind: String,
    pub direction: String,
    pub consumption: f64,
    pub angle: f64,
}

/// El HMAC se calcula sobre el correo normalizado; así el alta y el login coinciden.
fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

pub async fn create_user(
    pool: &PgPool,
    username: &str,
    email: &str,
    password: &str,
) -> Result<(), StorageError> {
    let (username, email) = (username.trim(), normalize_email(email));
    if username.is_empty() {
        return Err(StorageError::Invalid("el usuario no puede estar vacío"));
    }
    if !email.contains('@') {
        return Err(StorageError::Invalid("el correo no es válido"));
    }
    if password.is_empty() {
        return Err(StorageError::Invalid("la contraseña no puede estar vacía"));
    }

    // shortcut: sin UNIQUE en correo_hmac, dos altas simultáneas podrían duplicarlo; agregar el índice único.
    let created = sqlx::query(
        r#"INSERT INTO "Users" (username, correo_aes, correo_hmac, "contraseña")
           SELECT $1::varchar, $2::varchar, $3::varchar, $4::varchar
           WHERE NOT EXISTS (SELECT 1 FROM "Users" WHERE correo_hmac = $3::varchar)"#,
    )
    .bind(username)
    .bind(encrypt_email(&email)?)
    .bind(sign_email(&email)?)
    .bind(hash_password(password)?)
    .execute(pool)
    .await?;

    if created.rows_affected() == 0 {
        return Err(StorageError::EmailTaken);
    }
    Ok(())
}

/// Devuelve el id del usuario. Correo inexistente y contraseña errónea dan el mismo error.
pub async fn login(pool: &PgPool, email: &str, password: &str) -> Result<String, StorageError> {
    let row = sqlx::query(r#"SELECT id::text, "contraseña" FROM "Users" WHERE correo_hmac = $1"#)
        .bind(sign_email(&normalize_email(email))?)
        .fetch_optional(pool)
        .await?
        .ok_or(StorageError::InvalidCredentials)?;

    let hash: String = row
        .get::<Option<String>, _>(1)
        .ok_or(StorageError::InvalidCredentials)?;

    // verify_password devuelve Err(PasswordHash) cuando la contraseña no coincide.
    match verify_password(password, &hash) {
        Ok(_) => Ok(row.get(0)),
        Err(Argon2IdError::PasswordHash(_)) => Err(StorageError::InvalidCredentials),
        Err(error) => Err(error.into()),
    }
}

/// Guarda un movimiento terminado en `motor`; crea el tipo en `type_steps` si aún no existe.
pub async fn save_move(
    pool: &PgPool,
    user_id: &str,
    record: &MoveRecord,
) -> Result<(), StorageError> {
    // shortcut: sin UNIQUE en type_steps.type, dos procesos a la vez podrían duplicar el tipo; agregar el índice único.
    let step_id: Option<String> =
        sqlx::query_scalar("SELECT id::text FROM type_steps WHERE type = $1 LIMIT 1")
            .bind(record.kind)
            .fetch_optional(pool)
            .await?;
    let step_id = match step_id {
        Some(id) => id,
        None => {
            sqlx::query_scalar("INSERT INTO type_steps (type) VALUES ($1) RETURNING id::text")
                .bind(record.kind)
                .fetch_one(pool)
                .await?
        }
    };

    sqlx::query(
        "INSERT INTO motor (id_user, id_step, direccion, consumo, angulo)
         VALUES ($1::uuid, $2::uuid, $3, $4, $5)",
    )
    .bind(user_id)
    .bind(step_id)
    .bind(record.direction)
    .bind(record.consumption)
    .bind(record.angle)
    .execute(pool)
    .await?;
    Ok(())
}

/// Movimientos del usuario, del más reciente al más antiguo.
pub async fn list_motor(pool: &PgPool, user_id: &str) -> Result<Vec<MotorRow>, StorageError> {
    // shortcut: solo los últimos 50 y sin scroll en la TUI; paginar si hace falta ver más.
    let rows = sqlx::query(
        "SELECT t.type, m.direccion, m.consumo, m.angulo,
                to_char(m.created_at, 'YYYY-MM-DD HH24:MI:SS') AS created
         FROM motor m JOIN type_steps t ON t.id = m.id_step
         WHERE m.id_user = $1::uuid
         ORDER BY m.created_at DESC
         LIMIT 50",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .iter()
        .map(|row| MotorRow {
            created: row.get("created"),
            kind: row.get("type"),
            direction: row.get("direccion"),
            consumption: row.get("consumo"),
            angle: row.get("angulo"),
        })
        .collect())
}

/// Guarda un error en `warnings`.
pub async fn log_warning(
    pool: &PgPool,
    error: &str,
    description: &str,
) -> Result<(), StorageError> {
    sqlx::query("INSERT INTO warnings (error, description) VALUES ($1, $2)")
        .bind(error)
        .bind(description)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_is_normalized_before_signing() {
        assert_eq!(normalize_email("  Ana@Correo.COM "), "ana@correo.com");
    }
}
