import {
  agentLinks, forTicket, isChatCopy, mentionLink, mentionParts, mentionsIn, plainMentions,
  editableMentions, restoreMentions, sendable, shownPrompt, shownText, withoutAgents,
} from './mentions';

const file = mentionLink('/p/My File (1).txt');
const dir = mentionLink('/p/board/');
const agent = mentionLink('agent:a1/T-34 [x] @y');
const board = mentionLink('agent:a2/Board');

describe('mention links', () => {
  it('round-trips files, folders and agents', () => {
    expect(file).toBe('[@My File (1).txt](file:///p/My%20File%20%281%29.txt)');
    expect(dir).toBe('[@board/](file:///p/board/)');
    expect(agent).toBe('[@T-34 -x- -y](agent:a1/T-34%20%5Bx%5D%20%40y)');
    const text = `a ${file} b ${dir}${agent}`;
    expect(mentionsIn(text).map((m) => m.ref)).toEqual(['/p/My File (1).txt', '/p/board/', 'agent:a1/T-34 [x] @y']);
    const [first] = mentionsIn(text);
    expect(text.slice(first.start, first.end)).toBe(file);
  });
  it('reads the name from the target, whatever the label says', () => {
    expect(mentionsIn('[@My%20File.txt](file:///p/My%20File.txt)')[0].ref).toBe('/p/My File.txt');
    expect(plainMentions('[@other](file:///p/My%20File.txt)')).toBe('@My File.txt');
  });
  it('leaves what it cannot read alone', () => {
    for (const t of ['[@a](file://p/a)', '[@a](file:///p/%E0%A4%A)', '[@a](agent:noslash)', '[a](file:///p/a)', '[@a](https://x/a)']) expect(mentionsIn(t)).toEqual([]);
  });
});

describe('shown forms', () => {
  it('names chips, with the parent when two read the same', () => {
    const text = `${mentionLink('/p/x/board.ts')} and ${mentionLink('/p/y/board.ts')}?! ok`;
    expect(mentionParts(text)).toEqual([
      { ref: '/p/x/board.ts', name: 'x/board.ts', tail: '' },
      { text: ' and ' },
      { ref: '/p/y/board.ts', name: 'y/board.ts', tail: '?!' },
      { text: ' ok' },
    ]);
    expect(shownText(text)).toBe('x/board.ts and y/board.ts?! ok');
    expect(plainMentions(text)).toBe('@board.ts and @board.ts?! ok');
  });
  it('takes agents out, or keeps only them', () => {
    expect(withoutAgents(` ${board} `)).toBe('');
    expect(withoutAgents(`see ${dir} ${board}`)).toBe(`see ${dir}`);
    expect(agentLinks(`a ${board} b ${dir} ${agent}`)).toBe(`${board} ${agent}`);
  });
  it('writes a ticket’s words', () => {
    const png = mentionLink('/p/a.png');
    expect(forTicket(`on ${mentionLink('/r/x.ts')} with ${board} ${png} ${png}`)).toEqual({
      text: 'on /r/x.ts with @Board /p/a.png /p/a.png',
      images: ['/p/a.png'],
    });
  });
  it('shows a prompt as the runtime will', () => {
    const png = mentionLink('/p/a.png');
    expect(shownPrompt(`see ${png}`, ['/p/a.png', '/p/b.txt', '/p/c/'])).toBe('see @a.png\n\n@b.txt @c/');
    expect(shownPrompt('', ['/p/b.txt'])).toBe('@b.txt');
    expect(shownPrompt('hi', [])).toBe('hi');
  });
});

describe('sendable', () => {
  it('copies each agent once and links the copy', async () => {
    const calls: string[] = [];
    const png = mentionLink('/p/a.png');
    const sent = await sendable(`${board} then ${png} ${board} ${agent}`, async (id, name) => {
      calls.push(`${id} ${name}`);
      return `/c/${id}`;
    });
    expect(calls).toEqual(['a2 Board', 'a1 T-34 [x] @y']);
    expect(sent).toEqual({
      text: `${mentionLink('/c/a2')} then ${png} ${mentionLink('/c/a2')} ${mentionLink('/c/a1')}`,
      images: ['/p/a.png'],
      mentions: ['a2', 'a1'],
    });
  });
  it('rejects when a copy fails', async () => {
    await expect(sendable(board, () => Promise.reject(new Error('gone')))).rejects.toThrow('gone');
  });
});

describe('restoreMentions', () => {
  const original = `ask ${board} about ${dir} and ${mentionLink('/p/a.ts')}`;
  it('puts the links back over names left intact', () => {
    expect(restoreMentions('please ask @Board about @board/ and @a.ts.', original)).toBe(`please ask ${board} about ${dir} and ${mentionLink('/p/a.ts')}.`);
  });
  it('drops a name no longer there', () => {
    expect(restoreMentions('ask about @board/ and @a.tsx', original)).toBe(`ask about ${dir} and @a.tsx`);
  });
  it('gives back the message as it was when nothing changed', () => {
    for (const t of [`${board}-style`, `${board}は今`, `tell @Board: read ${board}`]) expect(restoreMentions(editableMentions(t), t)).toBe(t);
  });
  it('keeps a link where it was when the edit is elsewhere', () => {
    const t = `tell @Board: read ${board}`;
    expect(restoreMentions(editableMentions(t) + ' now', t)).toBe(`${t} now`);
    expect(restoreMentions('please ' + editableMentions(t), t)).toBe(`please ${t}`);
  });
  it('tells two files of one name apart by their folders', () => {
    const a = mentionLink('/p/a/index.ts');
    const b = mentionLink('/p/b/index.ts');
    const t = `compare ${a} with ${b}`;
    expect(editableMentions(t)).toBe('compare @a/index.ts with @b/index.ts');
    expect(restoreMentions('look at @b/index.ts', t)).toBe(`look at ${b}`);
  });
});

describe('isChatCopy', () => {
  it('knows a chat copy’s path', () => {
    expect(isChatCopy('/d/chats/1760000000000000000/Board')).toBe(true);
    expect(isChatCopy('/d/chats/1/Board')).toBe(false);
  });
});
