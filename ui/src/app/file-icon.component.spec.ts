import { TestBed } from '@angular/core/testing';
import { FileIconComponent, loadFileIcons } from './file-icon.component';
import { applyTheme } from './theme';

describe('FileIconComponent', () => {
  afterEach(() => applyTheme('dark'));

  it('draws the icon as decoration and follows the theme', async () => {
    await loadFileIcons();
    applyTheme('nord');
    const f = TestBed.createComponent(FileIconComponent);
    f.componentRef.setInput('name', 'README.md');
    f.detectChanges();
    const img = (f.nativeElement as HTMLElement).querySelector('img')!;
    expect(img.getAttribute('src')).toBe('file-icons/file_type_markdown_on_dark.svg');
    expect(img.getAttribute('alt')).toBe('');
    applyTheme('latte');
    f.detectChanges();
    expect(img.getAttribute('src')).toBe('file-icons/file_type_markdown.svg');
  });
});
