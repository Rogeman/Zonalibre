-- Conexiones de IA que valen para todos los blogs del usuario: blog_id NULL.
-- Con blog_id NULL el agente elige el blog en cada llamada (argumento «blog») entre los blogs
-- de los que el usuario es miembro, con su rol en cada uno.
ALTER TABLE api_tokens MODIFY blog_id BIGINT NULL;
ALTER TABLE oauth_codes MODIFY blog_id BIGINT NULL;
