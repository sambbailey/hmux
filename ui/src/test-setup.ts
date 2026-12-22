// Runs before every spec file: the Claude model list starts as the mock
// Claude Code's (in the app it loads from `claude_models` at runtime).
import { beforeEach } from 'vitest';
import { MOCK_CLAUDE_MODELS } from './app/mock-api';
import { setClaudeModels } from './app/model';

beforeEach(() => setClaudeModels(MOCK_CLAUDE_MODELS));
