-- OAuth 2.1 para conectar agentes de IA (claude.ai, ChatGPT...) sin copiar tokens.
-- Una conexión OAuth es una fila de api_tokens con client_id, caducidad y token de renovación.
ALTER TABLE api_tokens
    ADD COLUMN client_id VARCHAR(64) NULL,
    ADD COLUMN expires_at DATETIME NULL,
    ADD COLUMN refresh_hash CHAR(64) NULL UNIQUE,
    ADD COLUMN refresh_expires_at DATETIME NULL;

-- Clientes registrados solos (RFC 7591): públicos, sin secreto, con PKCE obligatorio
CREATE TABLE oauth_clients (
    id            VARCHAR(64) NOT NULL PRIMARY KEY,
    name          VARCHAR(200) NOT NULL,
    redirect_uris TEXT NOT NULL,
    created_at    DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- Códigos de autorización: un solo uso, 10 minutos
CREATE TABLE oauth_codes (
    code_hash    CHAR(64) NOT NULL PRIMARY KEY,
    client_id    VARCHAR(64) NOT NULL,
    user_id      BIGINT NOT NULL,
    blog_id      BIGINT NOT NULL,
    scopes       VARCHAR(100) NOT NULL,
    redirect_uri TEXT NOT NULL,
    challenge    VARCHAR(128) NOT NULL,
    expires_at   DATETIME NOT NULL
);
