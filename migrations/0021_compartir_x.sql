-- Ajuste por blog: tras publicar una entrada, el panel ofrece compartirla en X (intención web, sin API).
ALTER TABLE blogs ADD COLUMN IF NOT EXISTS share_x BOOLEAN NOT NULL DEFAULT TRUE;
