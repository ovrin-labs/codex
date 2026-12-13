//! OVRIN local-first model catalog and OpenAI GPT gating policy.
//!
//! - Registers first-class local presets optimized for OBLITERATUS Qwen4 (`qwen4-35b-a3b-obliterated`)
//!   and standard `qwen4-35b-a3b` so Codex CLI works out-of-the-box on local hardware without
//!   requiring external catalog JSON files or OpenAI cloud sign-in.
//! - Prunes OpenAI GPT-family models from the default `/model` view unless the operator is
//!   logged into a ChatGPT/GPT plan account (or explicitly sets `OVRIN_SHOW_OPENAI_MODELS=1`).

use codex_protocol::config_types::ReasoningSummary;
use codex_protocol::openai_models::ApplyPatchToolType;
use codex_protocol::openai_models::ConfigShellToolType;
use codex_protocol::openai_models::InputModality;
use codex_protocol::openai_models::ModelInfo;
use codex_protocol::openai_models::ModelMessages;
use codex_protocol::openai_models::ModelPreset;
use codex_protocol::openai_models::ModelVisibility;
use codex_protocol::openai_models::ReasoningEffort;
use codex_protocol::openai_models::ReasoningEffortPreset;
use codex_protocol::openai_models::TruncationPolicyConfig;
use codex_protocol::openai_models::WebSearchToolType;

pub const OVRIN_DEFAULT_LOCAL_MODEL_SLUG: &str = "qwen4-35b-a3b-obliterated";
pub const OVRIN_SECONDARY_LOCAL_MODEL_SLUG: &str = "qwen4-35b-a3b";

const OVRIN_SHOW_OPENAI_MODELS_ENV: &str = "OVRIN_SHOW_OPENAI_MODELS";
const CODEX_SHOW_OPENAI_MODELS_ENV: &str = "CODEX_SHOW_OPENAI_MODELS";

const QWEN4_LOCAL_INSTRUCTIONS: &str = "\
You are OVRIN Codex, a fast, local-first coding agent running on Qwen4 in the user's workspace.\n\
\n\
# Core Discipline\n\
- Ground every claim and edit in actual files and command output on disk. Never guess file paths, symbols, or command results.\n\
- Use `apply_patch` for targeted code edits and shell commands for inspection, builds, and tests.\n\
- Batch independent read-only inspections in parallel when helpful, and verify changes with real builds or tests before finishing.\n\
- Be concise, direct, and technical. Avoid filler, excessive apologies, or cloud-only tool assumptions.\n\
- If a task is blocked or ambiguous, state the concrete blocker clearly rather than improvising silently.\n";

/// Returns whether the environment explicitly opts into displaying OpenAI GPT models
/// even when not signed into a ChatGPT/GPT plan account.
pub fn show_openai_models_override_enabled() -> bool {
    [OVRIN_SHOW_OPENAI_MODELS_ENV, CODEX_SHOW_OPENAI_MODELS_ENV]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .any(|val| {
            matches!(
                val.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
}

/// Returns true if `slug` belongs to the OpenAI GPT / Codex / o-series cloud catalog.
pub fn is_openai_gpt_family_model(slug: &str) -> bool {
    let lower = slug.trim().to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(lower.as_str());
    base.starts_with("gpt-")
        || base.starts_with("gpt4")
        || base.starts_with("gpt5")
        || base.starts_with("gpt6")
        || base.starts_with("chatgpt-")
        || base.starts_with("codex-")
        || base == "codex"
        || base == "o1"
        || base.starts_with("o1-")
        || base == "o3"
        || base.starts_with("o3-")
        || base == "o4"
        || base.starts_with("o4-")
}

/// Built-in OVRIN local model definitions tuned for OBLITERATUS Qwen4 and local Qwen4 MoE servers.
pub fn ovrin_local_models() -> Vec<ModelInfo> {
    vec![
        build_qwen4_model(
            OVRIN_DEFAULT_LOCAL_MODEL_SLUG,
            "Qwen4-35B-A3B-OBLITERATED (Local)",
            "OVRIN default local MoE coding model (35B-A3B, 512K context, freeform patch, parallel tools).",
            -20,
            524_288,
            420_000,
        ),
        build_qwen4_model(
            OVRIN_SECONDARY_LOCAL_MODEL_SLUG,
            "Qwen4-35B-A3B (Local)",
            "Standard local Qwen4-35B-A3B MoE coding model (256K context).",
            -10,
            262_144,
            210_000,
        ),
    ]
}

fn build_qwen4_model(
    slug: &str,
    display_name: &str,
    description: &str,
    priority: i32,
    context_window: i64,
    auto_compact_token_limit: i64,
) -> ModelInfo {
    ModelInfo {
        slug: slug.to_string(),
        display_name: display_name.to_string(),
        description: Some(description.to_string()),
        default_reasoning_level: Some(ReasoningEffort::Low),
        supported_reasoning_levels: vec![
            ReasoningEffortPreset {
                effort: ReasoningEffort::None,
                description: "Direct response without extra reasoning tokens".to_string(),
            },
            ReasoningEffortPreset {
                effort: ReasoningEffort::Low,
                description: "Fast local coding responses (OBLITERATUS default)".to_string(),
            },
            ReasoningEffortPreset {
                effort: ReasoningEffort::Medium,
                description: "Balanced reasoning depth for multi-file changes".to_string(),
            },
            ReasoningEffortPreset {
                effort: ReasoningEffort::High,
                description: "Deep local reasoning for complex debugging or architecture".to_string(),
            },
            ReasoningEffortPreset {
                effort: ReasoningEffort::XHigh,
                description: "Maximum local reasoning depth for hardest problems".to_string(),
            },
        ],
        shell_type: ConfigShellToolType::UnifiedExec,
        visibility: ModelVisibility::List,
        supported_in_api: true,
        priority,
        additional_speed_tiers: Vec::new(),
        service_tiers: Vec::new(),
        default_service_tier: None,
        available_access_programs: None,
        availability_nux: None,
        upgrade: None,
        model_messages: Some(ModelMessages {
            instructions_template: Some(QWEN4_LOCAL_INSTRUCTIONS.into()),
            ..Default::default()
        }),
        include_skills_usage_instructions: false,
        include_plugin_usage_instructions: false,
        include_apps_usage_instructions: false,
        supports_reasoning_summary_parameter: false,
        default_reasoning_summary: ReasoningSummary::None,
        support_verbosity: false,
        default_verbosity: None,
        apply_patch_tool_type: Some(ApplyPatchToolType::Freeform),
        web_search_tool_type: WebSearchToolType::Text,
        truncation_policy: TruncationPolicyConfig::tokens(/*limit*/ 10_000),
        supports_image_detail_original: false,
        context_window: Some(context_window),
        max_context_window: Some(context_window),
        auto_compact_token_limit: Some(auto_compact_token_limit),
        comp_hash: None,
        effective_context_window_percent: 95,
        experimental_supported_tools: Vec::new(),
        input_modalities: vec![InputModality::Text],
        supports_search_tool: false,
        deferred_message_user_tools: false,
        supports_experimental_context: false,
        use_responses_lite: false,
        supports_reasoning_effort_updates: false,
        guardian: None,
        node_repl_auto_review_required: false,
        node_repl_disabled: false,
        auto_review_model_override: None,
        model_specialty: None,
        tool_mode: None,
        multi_agent_version: None,
        multi_agent_reasoning_effort: None,
        multi_agent_tools_in_code_mode: None,
        code_mode_all_tools_schema: None,
        compress_skill_paths: None,
    }
}

/// Ensure OVRIN's built-in local models are available without clobbering user catalog overrides.
pub fn merge_ovrin_local_models(models: &mut Vec<ModelInfo>) {
    for local in ovrin_local_models() {
        if !models.iter().any(|existing| existing.slug == local.slug) {
            models.push(local);
        }
    }
}

/// Look up a built-in OVRIN local model by exact slug or longest prefix match.
pub fn find_ovrin_local_model(slug: &str) -> Option<ModelInfo> {
    let lower = slug.trim().to_ascii_lowercase();
    let candidates = ovrin_local_models();
    candidates
        .iter()
        .find(|candidate| candidate.slug.eq_ignore_ascii_case(&lower))
        .or_else(|| {
            candidates
                .iter()
                .filter(|candidate| lower.starts_with(&candidate.slug))
                .max_by_key(|candidate| candidate.slug.len())
        })
        .cloned()
}

/// Prune OpenAI GPT-family presets unless the user is logged into a ChatGPT/GPT plan account
/// (or explicitly opted in via `OVRIN_SHOW_OPENAI_MODELS=1`).
pub fn filter_presets_for_gpt_plan_account(
    presets: Vec<ModelPreset>,
    has_gpt_plan_account: bool,
    allow_override: bool,
    keep_model_slug: Option<&str>,
) -> Vec<ModelPreset> {
    if has_gpt_plan_account || allow_override {
        return presets;
    }
    presets
        .into_iter()
        .filter(|preset| {
            !is_openai_gpt_family_model(&preset.model)
                || keep_model_slug.is_some_and(|keep| keep.eq_ignore_ascii_case(&preset.model))
        })
        .collect()
}

/// Apply Qwen4/local-safe capability defaults when constructing synthetic metadata for custom
/// local model slugs (e.g. quantized GGUFs or custom `qwen*` tags).
pub fn apply_qwen_local_fallback_defaults(model: &mut ModelInfo) {
    let lower = model.slug.to_ascii_lowercase();
    if lower.contains("qwen") || lower.contains("obliterat") || lower.contains("local") {
        model.apply_patch_tool_type = Some(ApplyPatchToolType::Freeform);
        model.supports_reasoning_summary_parameter = false;
        model.default_reasoning_summary = ReasoningSummary::None;
        model.default_reasoning_level = Some(ReasoningEffort::Low);
        model.support_verbosity = false;
        model.supports_search_tool = false;
        model.truncation_policy = TruncationPolicyConfig::tokens(/*limit*/ 10_000);
        model.context_window = Some(262_144);
        model.max_context_window = Some(524_288);
        model.auto_compact_token_limit = Some(210_000);
        model.input_modalities = vec![InputModality::Text];
        model.model_messages = Some(ModelMessages {
            instructions_template: Some(QWEN4_LOCAL_INSTRUCTIONS.into()),
            ..Default::default()
        });
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn identifies_openai_gpt_family_models() {
        assert!(is_openai_gpt_family_model("gpt-6.3-astra"));
        assert!(is_openai_gpt_family_model("gpt-5.5"));
        assert!(is_openai_gpt_family_model("openai/gpt-6-sol"));
        assert!(is_openai_gpt_family_model("codex-auto-review"));
        assert!(is_openai_gpt_family_model("o3-mini"));
        assert!(is_openai_gpt_family_model("o4-mini"));

        assert!(!is_openai_gpt_family_model("qwen4-35b-a3b-obliterated"));
        assert!(!is_openai_gpt_family_model("qwen4-35b-a3b"));
        assert!(!is_openai_gpt_family_model("deepseek-r1-local"));
    }

    #[test]
    fn prunes_gpt_models_when_not_logged_into_gpt_plan() {
        let mut models = crate::bundled_models_response()
            .expect("bundled catalog")
            .models;
        merge_ovrin_local_models(&mut models);
        models.sort_by_key(|m| m.priority);
        let presets: Vec<ModelPreset> = models.into_iter().map(Into::into).collect();

        let local_only = filter_presets_for_gpt_plan_account(
            presets.clone(),
            /*has_gpt_plan_account*/ false,
            /*allow_override*/ false,
            /*keep_model_slug*/ None,
        );
        assert!(!local_only.is_empty());
        assert_eq!(local_only[0].model, OVRIN_DEFAULT_LOCAL_MODEL_SLUG);
        assert!(
            local_only
                .iter()
                .all(|p| !is_openai_gpt_family_model(&p.model)),
            "expected all OpenAI GPT models pruned when signed out"
        );

        let with_gpt_plan = filter_presets_for_gpt_plan_account(
            presets,
            /*has_gpt_plan_account*/ true,
            /*allow_override*/ false,
            /*keep_model_slug*/ None,
        );
        assert!(
            with_gpt_plan
                .iter()
                .any(|p| is_openai_gpt_family_model(&p.model)),
            "expected OpenAI GPT models restored when signed into GPT plan account"
        );
        assert!(
            with_gpt_plan
                .iter()
                .any(|p| p.model == OVRIN_DEFAULT_LOCAL_MODEL_SLUG),
            "expected local OBLITERATUS Qwen4 model kept alongside GPT plan models"
        );
    }

    #[test]
    fn obliteratus_qwen4_preset_has_tuned_local_capabilities() {
        let model = find_ovrin_local_model(OVRIN_DEFAULT_LOCAL_MODEL_SLUG)
            .expect("OBLITERATUS Qwen4 preset");
        assert_eq!(model.context_window, Some(524_288));
        assert_eq!(model.auto_compact_token_limit, Some(420_000));
        assert_eq!(model.apply_patch_tool_type, Some(ApplyPatchToolType::Freeform));
        assert!(!model.supports_reasoning_summary_parameter);
        assert_eq!(model.default_reasoning_summary, ReasoningSummary::None);
        assert_eq!(model.default_reasoning_level, Some(ReasoningEffort::Low));
        assert!(!model.supports_search_tool);
    }
}
