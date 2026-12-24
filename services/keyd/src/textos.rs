//! Os textos dos pedidos de senha na Faixa de Confiança. O `xtask` inclui
//! este arquivo para conferir a captura.

/// Volume novo, primeira digitação.
pub const CRIAR: &str = "Crie a senha do volume novo.";
/// Volume novo, confirmação.
pub const REPETIR: &str = "Digite de novo a senha do volume novo.";
/// Desbloqueio.
pub const ABRIR: &str =
    "Digite a senha do volume para desbloqueá-lo. A chave de recuperação também serve.";
/// Desbloqueio depois de um erro.
pub const ERRADA: &str =
    "Senha incorreta. Digite de novo a senha do volume ou a chave de recuperação.";
