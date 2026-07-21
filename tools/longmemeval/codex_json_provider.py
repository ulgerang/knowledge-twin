#!/usr/bin/env python3
"""Restricted Codex CLI JSON provider shared by benchmark projections."""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
import subprocess
import tempfile
import time


PROVIDER_POLICY_VERSION = "codex-json-no-tools-v1"
DISABLED_FEATURES = (
    "apply_patch_freeform",
    "apply_patch_streaming_events",
    "apps",
    "artifact",
    "auth_elicitation",
    "browser_use",
    "browser_use_external",
    "browser_use_full_cdp_access",
    "code_mode",
    "code_mode_host",
    "code_mode_only",
    "computer_use",
    "default_mode_request_user_input",
    "deferred_executor",
    "enable_fanout",
    "enable_mcp_apps",
    "goals",
    "hooks",
    "image_generation",
    "in_app_browser",
    "multi_agent_v2",
    "multi_agent",
    "network_proxy",
    "non_prefixed_mcp_tool_names",
    "plugin_sharing",
    "plugins",
    "remote_plugin",
    "request_permissions_tool",
    "shell_snapshot",
    "shell_tool",
    "skill_mcp_dependency_install",
    "standalone_web_search",
    "tool_call_mcp_elicitation",
    "tool_search_always_defer_mcp_tools",
    "tool_suggest",
    "unified_exec",
    "unified_exec_zsh_fork",
    "workspace_dependencies",
)


@dataclass(frozen=True)
class ProviderResult:
    raw_output: str
    elapsed_ms: float


def required_string(value: str, field: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"{field} must be a nonblank string")
    return value


class CodexCliJsonProvider:
    """Run one schema-bound prompt without workspace access or persistence."""

    provider_name = "codex-cli"

    def __init__(
        self,
        *,
        model: str,
        reasoning_effort: str,
        schema_path: Path,
        timeout_seconds: int,
        executable: str = "codex",
    ) -> None:
        if reasoning_effort not in {"low", "medium", "high"}:
            raise ValueError("reasoning effort must be low, medium, or high")
        if timeout_seconds < 1:
            raise ValueError("timeout_seconds must be positive")
        if not schema_path.is_file():
            raise ValueError(f"schema does not exist: {schema_path}")
        self.requested_model = required_string(model, "model")
        self.reasoning_effort = reasoning_effort
        self.schema_path = schema_path.resolve()
        self.timeout_seconds = timeout_seconds
        self.executable = executable
        version = subprocess.run(
            [executable, "--version"],
            check=True,
            capture_output=True,
            text=True,
            timeout=30,
        ).stdout.strip()
        self.provider_version = (
            f"{required_string(version, 'codex version')};policy={PROVIDER_POLICY_VERSION}"
        )

    def command(self, output_path: Path, working_directory: Path) -> list[str]:
        command = [self.executable, "exec"]
        for feature in DISABLED_FEATURES:
            command.extend(("--disable", feature))
        command.extend(
            (
                "--model",
                self.requested_model,
                "--config",
                f'model_reasoning_effort="{self.reasoning_effort}"',
                "--config",
                'approval_policy="never"',
                "--config",
                "mcp_servers={}",
                "--strict-config",
                "--sandbox",
                "read-only",
                "--cd",
                str(working_directory),
                "--skip-git-repo-check",
                "--ephemeral",
                "--ignore-user-config",
                "--ignore-rules",
                "--output-schema",
                str(self.schema_path),
                "--output-last-message",
                str(output_path),
                "--color",
                "never",
                "-",
            )
        )
        return command

    def generate_json(self, prompt: str) -> ProviderResult:
        started = time.perf_counter()
        with tempfile.TemporaryDirectory(prefix="kt-codex-json-") as directory:
            working_directory = Path(directory)
            output_path = working_directory / "last-message.json"
            try:
                completed = subprocess.run(
                    self.command(output_path, working_directory),
                    input=prompt,
                    capture_output=True,
                    text=True,
                    timeout=self.timeout_seconds,
                )
            except subprocess.TimeoutExpired as error:
                raise RuntimeError("Codex JSON provider timed out") from error
            if completed.returncode != 0:
                raise RuntimeError(
                    f"Codex JSON provider exited with status {completed.returncode}"
                )
            try:
                raw_output = output_path.read_text(encoding="utf-8")
            except OSError as error:
                raise RuntimeError("Codex JSON provider wrote no final output") from error
        return ProviderResult(
            raw_output=raw_output,
            elapsed_ms=(time.perf_counter() - started) * 1_000,
        )
