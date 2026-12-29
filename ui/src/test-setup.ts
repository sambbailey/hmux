// Runs before every spec file: the Claude model list starts as the mock
// Claude Code's (in the app it loads from `claude_models` at runtime).
import { beforeEach } from 'vitest';
import { MOCK_CLAUDE_MODELS } from './app/mock-api';
import { setClaudeModels } from './app/model';

beforeEach(() => setClaudeModels(MOCK_CLAUDE_MODELS));

// Overview open in one test must not be open again in the next, as it is after a relaunch.
beforeEach(() => localStorage.removeItem('hmux.overview.open'));
