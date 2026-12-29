import { ComponentFixture, TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi } from '../api.service';
import { loadFileIcons } from '../file-icon.component';
import { FilesViewComponent } from './files-view.component';
import { FilesViewService } from './files-view.service';

const FILE = '.hmux/commands.json';

describe('FilesViewComponent: a file asked for', () => {
  // The view keeps each project's tabs for the life of the module: fresh ids per test.
  let n = 0;
  let a = '';
  let b = '';
  let fileRead: ReturnType<typeof vi.fn>;

  // Loaded once up front: the first import is slower than `flush` waits.
  beforeAll(async () => void (await Promise.all([import('./cm'), loadFileIcons()])));

  beforeEach(() => {
    [a, b] = [`a-asked${n}`, `b-asked${n}`];
    n++;
    Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList;
    fileRead = vi.fn(async () => ({ text: 'the text', version: '1', size: 8, tooLarge: false }));
    TestBed.configureTestingModule({
      providers: [
        {
          provide: HmuxApi,
          useValue: { fileRead, filesList: vi.fn(async () => []), fileVersion: vi.fn(async () => '1'), gitStatus: vi.fn(async () => null) },
        },
      ],
    });
  });

  async function flush(f: ComponentFixture<FilesViewComponent>) {
    for (let i = 0; i < 4; i++) {
      await new Promise((r) => setTimeout(r));
      f.detectChanges();
      await f.whenStable();
    }
  }

  function show(ws: string) {
    const f = TestBed.createComponent(FilesViewComponent);
    f.componentRef.setInput('workspaceId', ws);
    f.detectChanges();
    return f;
  }

  async function goTo(f: ComponentFixture<FilesViewComponent>, ws: string) {
    f.componentRef.setInput('workspaceId', ws);
    f.detectChanges();
    await flush(f);
  }

  it('is dropped when the project changes before the view takes it', async () => {
    const f = show(a);
    TestBed.inject(FilesViewService).ask(a, FILE);
    await goTo(f, b);
    await goTo(f, a);
    expect(f.componentInstance.openFiles()).toEqual([]);
    expect(fileRead).not.toHaveBeenCalled();
  });

  it('is dropped by a view that opens on another project', async () => {
    TestBed.inject(FilesViewService).ask(a, FILE);
    const f = show(b);
    await flush(f);
    await goTo(f, a);
    expect(f.componentInstance.openFiles()).toEqual([]);
  });

  it('shows each row with the icon its name gets; a folded chain goes by its first folder', async () => {
    const tree: Record<string, { name: string; dir: boolean; ignored: boolean }[]> = {
      '': [
        { name: 'docs/plans', dir: true, ignored: false },
        { name: 'main.rs', dir: false, ignored: false },
        { name: 'odd', dir: false, ignored: false },
      ],
    };
    const api = TestBed.inject(HmuxApi) as unknown as { filesList: ReturnType<typeof vi.fn> };
    api.filesList.mockImplementation(async (_ws: string, dir: string) => tree[dir] ?? []);
    const f = show(a);
    await flush(f);
    const icons = () => [...(f.nativeElement as HTMLElement).querySelectorAll('.row img')].map((i) => i.getAttribute('src'));
    expect(icons()).toEqual(['file-icons/folder_type_docs.svg', 'file-icons/file_type_rust.svg', 'file-icons/default_file.svg']);
    (f.nativeElement as HTMLElement).querySelector<HTMLElement>('.row')!.click();
    await flush(f);
    expect(icons()[0]).toBe('file-icons/folder_type_docs_opened.svg');
  });

  it('is read again when its tab only holds an error', async () => {
    fileRead.mockRejectedValueOnce('.hmux/commands.json is outside the workspace');
    const f = show(a);
    await flush(f);
    await f.componentInstance.openFile(FILE);
    await flush(f);
    const el = f.nativeElement as HTMLElement;
    expect(el.textContent).toContain('is outside the workspace');
    TestBed.inject(FilesViewService).ask(a, FILE);
    await flush(f);
    expect(fileRead).toHaveBeenCalledTimes(2);
    expect(el.querySelector('.cm-content')?.textContent).toBe('the text');
    expect(el.textContent).not.toContain('is outside the workspace');
  });
});
