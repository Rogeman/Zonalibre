-- Tokens de comentario ya usados (un solo uso) y envíos rechazados por el antispam
CREATE TABLE comment_tokens (
    nonce CHAR(32) NOT NULL PRIMARY KEY,
    used_at DATETIME NOT NULL,
    KEY (used_at)
);
CREATE TABLE comment_rejects (
    day DATE NOT NULL,
    reason VARCHAR(32) NOT NULL,
    n INT NOT NULL DEFAULT 0,
    PRIMARY KEY (day, reason)
);
