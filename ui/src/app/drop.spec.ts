import { chatPaths, shellPaths } from './drop';

describe('dropped file paths', () => {
  it('shell: backslash-escapes like Terminal.app, space-separated, trailing space', () => {
    expect(shellPaths(['/a/My File.png', '/b/x.ts'])).toBe('/a/My\\ File.png /b/x.ts ');
    expect(shellPaths(["/c/it's (1)&$x.txt"])).toBe("/c/it\\'s\\ \\(1\\)\\&\\$x.txt ");
    expect(shellPaths([])).toBe('');
  });

  it('chat: quotes only paths with spaces', () => {
    expect(chatPaths(['/a/My File.png', '/b/x.ts'])).toBe('"/a/My File.png" /b/x.ts');
    expect(chatPaths([])).toBe('');
  });
});
