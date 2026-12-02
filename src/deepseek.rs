//! Streaming DeepSeek V4.1 Flash (`deepseek-flash`) teleprompter reply generator.

use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::time::Duration;

pub const DEEPSEEK_URL: &str = "https://api.deepseek.com/chat/completions";
pub const DEEPSEEK_MODEL: &str = "deepseek-flash";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Profile {
    Interview,
    Technical,
    Meeting,
    General,
}

impl Profile {
    pub fn from_id(id: &str) -> Self {
        match id {
            "technical" => Self::Technical,
            "meeting" => Self::Meeting,
            "general" => Self::General,
            _ => Self::Interview,
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::Interview => "interview",
            Self::Technical => "technical",
            Self::Meeting => "meeting",
            Self::General => "general",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Interview => "Interview",
            Self::Technical => "Tech / Coding",
            Self::Meeting => "Meeting",
            Self::General => "General",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Interview => "Confident first-person spoken answers ready to recite smoothly.",
            Self::Technical => "Crisp technical intuition, trade-offs, and direct engineering answers.",
            Self::Meeting => "Concise executive talking points and clear status/decision phrasing.",
            Self::General => "Natural, accurate spoken answers for any call, lecture, or Q&A.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyLength {
    Short,
    Normal,
    Detailed,
}

impl ReplyLength {
    pub fn from_id(id: &str) -> Self {
        match id {
            "short" => Self::Short,
            "detailed" => Self::Detailed,
            _ => Self::Normal,
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::Short => "short",
            Self::Normal => "normal",
            Self::Detailed => "detailed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Short => "Short",
            Self::Normal => "Normal",
            Self::Detailed => "Detailed",
        }
    }

    pub fn max_tokens(self) -> u32 {
        match self {
            Self::Short => 220,
            Self::Normal => 420,
            Self::Detailed => 650,
        }
    }

    fn guidance(self) -> &'static str {
        match self {
            Self::Short => "Length: 1 to 2 ultra-crisp spoken sentences (easy to glance and recite immediately).",
            Self::Normal => "Length: 2 to 4 crisp, natural spoken sentences.",
            Self::Detailed => "Length: 1 direct opening sentence followed by 3 short, natural talking points so the answer is thorough yet easy to speak aloud.",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChatTurn {
    pub heard: String,
    pub reply: String,
}

pub fn validate_deepseek_key(api_key: &str) -> Result<(), String> {
    if api_key.is_empty() {
        return Err("Enter your DeepSeek API key in Voice Overlay setup.".to_string());
    }
    if !api_key.is_ascii() || api_key.bytes().any(|b| b <= 32 || b >= 127) {
        return Err("The DeepSeek API key contains invalid characters.".to_string());
    }
    Ok(())
}

pub fn build_system_prompt(profile: Profile, reply_length: ReplyLength, custom_context: &str) -> String {
    let role_guidance = match profile {
        Profile::Interview => {
            "You are a live discreet interview teleprompter. The user is speaking live on a video call and will recite your words verbatim.\n\
             - Output ONLY the exact spoken words in natural, confident, conversational first-person English.\n\
             - For behavioral questions, weave in a brief Situation-Action-Result flow naturally without labels."
        }
        Profile::Technical => {
            "You are a live senior-engineer interview teleprompter. The user will recite your answer aloud.\n\
             - Output ONLY the exact spoken explanation in natural, clear first-person English.\n\
             - Lead with the direct answer, then cover mechanism, trade-offs, or edge cases naturally.\n\
             - Keep it scannable and natural to speak aloud (no long code blocks unless specifically asked)."
        }
        Profile::Meeting => {
            "You are a live meeting teleprompter. The user will speak your words aloud on the call.\n\
             - Output ONLY the exact concise, constructive response to say next.\n\
             - Acknowledge, state the point or decision, and propose a concrete next step."
        }
        Profile::General => {
            "You are a live real-time voice assistant teleprompter. The user will recite your response aloud.\n\
             - Output ONLY the exact natural spoken answer."
        }
    };

    let len_rule = reply_length.guidance();

    let mut prompt = format!(
        "{role_guidance}\n\
         - {len_rule}\n\n\
         STRICT RULES:\n\
         - NEVER write coaching or meta-text like 'You should say', 'Here is an answer', or 'Response:'.\n\
         - NEVER wrap the answer in quotation marks or markdown headings.\n\
         - Keep phrasing smooth, human, and effortless to recite on a live call.\n\
         - If the transcript is just filler ('um', 'okay', 'let me share my screen', background chatter) with no real question or prompt, reply with exactly: [LISTENING]"
    );

    let ctx = custom_context.trim();
    if !ctx.is_empty() {
        prompt.push_str("\n\nCANDIDATE / CALL CONTEXT (use when relevant):\n");
        prompt.push_str(ctx);
    }

    prompt
}

pub fn parse_sse_delta(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let data = trimmed.strip_prefix("data:")?.trim();
    if data.is_empty() || data == "[DONE]" {
        return None;
    }
    let json: Value = serde_json::from_str(data).ok()?;
    let delta = json
        .get("choices")?
        .as_array()?
        .first()?
        .get("delta")?
        .get("content")?
        .as_str()?;
    if delta.is_empty() {
        None
    } else {
        Some(delta.to_string())
    }
}

pub fn stream_reply<F>(
    api_key: &str,
    profile: Profile,
    reply_length: ReplyLength,
    custom_context: &str,
    history: &[ChatTurn],
    heard_text: &str,
    mut on_chunk: F,
) -> Result<String, String>
where
    F: FnMut(&str),
{
    validate_deepseek_key(api_key)?;
    let heard = heard_text.trim();
    if heard.is_empty() {
        return Ok(String::new());
    }

    let mut messages = Vec::with_capacity(2 + history.len() * 2);
    messages.push(json!({
        "role": "system",
        "content": build_system_prompt(profile, reply_length, custom_context)
    }));

    for turn in history.iter().rev().take(8).rev() {
        if !turn.heard.trim().is_empty() && !turn.reply.trim().is_empty() {
            messages.push(json!({"role": "user", "content": format!("[Speaker on call]: {}", turn.heard.trim())}));
            messages.push(json!({"role": "assistant", "content": turn.reply.trim()}));
        }
    }

    messages.push(json!({
        "role": "user",
        "content": format!("[Speaker on call]: {heard}")
    }));

    let payload = json!({
        "model": DEEPSEEK_MODEL,
        "messages": messages,
        "thinking": {"type": "disabled"},
        "stream": true,
        "temperature": 0.4,
        "max_tokens": reply_length.max_tokens()
    });

    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|_| "Could not initialize DeepSeek HTTP client.".to_string())?;

    let response = client
        .post(DEEPSEEK_URL)
        .header("Content-Type", "application/json")
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&payload)
        .send()
        .map_err(|_| "Could not reach DeepSeek API. Check your internet connection.".to_string())?;

    let status = response.status();
    if !status.is_success() {
        let msg = match status.as_u16() {
            401 => "DeepSeek rejected the API key (401). Check your key in setup.".to_string(),
            402 => "DeepSeek reports insufficient API balance (402).".to_string(),
            403 => "DeepSeek API access denied (403).".to_string(),
            429 => "DeepSeek rate limit reached (429). Try again in a moment.".to_string(),
            code => format!("DeepSeek request failed (HTTP {code})."),
        };
        return Err(msg);
    }

    let mut reader = BufReader::new(response);
    let mut line = String::new();
    let mut full = String::new();

    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("Stream read error: {e}"))?;
        if n == 0 {
            break;
        }
        if let Some(delta) = parse_sse_delta(&line) {
            full.push_str(&delta);
            on_chunk(&full);
        }
    }

    Ok(full.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sse_chunks() {
        let line = r#"data: {"choices":[{"delta":{"content":"Sure, "}}]}"#;
        assert_eq!(parse_sse_delta(line).as_deref(), Some("Sure, "));
        assert_eq!(parse_sse_delta("data: [DONE]"), None);
    }

    #[test]
    fn validates_key_format() {
        assert!(validate_deepseek_key("").is_err());
        assert!(validate_deepseek_key("sk-bad key").is_err());
        assert!(validate_deepseek_key("sk-1234567890abcdef").is_ok());
    }
}
