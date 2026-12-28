import { ComponentFixture, TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi } from '../api.service';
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
  beforeAll(async () => void (await import('./cm')));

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
