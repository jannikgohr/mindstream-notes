import { describe, expect, it } from 'vitest';
import { mermaidLanguageDescription, renderMermaidPreview } from './mermaid';

describe('mermaidLanguageDescription', () => {
  // Regression: the original no-op token (`() => null`) never advanced
  // the stream, so CodeMirror threw "Stream parser failed to advance
  // stream." on every highlight pass — which broke typing inside
  // mermaid code blocks entirely.
  it('parses content without throwing (token must advance the stream)', () => {
    const language = mermaidLanguageDescription.support!.language;
    const doc = 'graph TD\n  A-->B\n  B-->C';
    const tree = language.parser.parse(doc);
    expect(tree.length).toBe(doc.length);
  });

  it('is discoverable under the mermaid name and mmd alias', () => {
    expect(mermaidLanguageDescription.name).toBe('Mermaid');
    expect(mermaidLanguageDescription.alias).toContain('mmd');
  });
});

describe('renderMermaidPreview', () => {
  it('falls through for other languages', () => {
    expect(renderMermaidPreview('javascript', 'graph TD', () => {})).toBeNull();
  });

  it('skips empty fences so the user can type the first line in peace', () => {
    expect(renderMermaidPreview('mermaid', '   \n ', () => {})).toBeNull();
  });

  it('returns a placeholder for mermaid content, case-insensitively', () => {
    expect(
      renderMermaidPreview('Mermaid', 'graph TD', () => {})
    ).toBeInstanceOf(HTMLElement);
    expect(
      renderMermaidPreview('mermaid', 'graph TD', () => {})
    ).toBeInstanceOf(HTMLElement);
  });

  // Like Crepe: the preview shows a serialized copy of what we hand over,
  // never the element itself.
  function preview(content: string) {
    const container = document.createElement('div');
    document.body.append(container);
    const show = (value: null | string | HTMLElement) => {
      container.innerHTML =
        value instanceof HTMLElement ? value.outerHTML : (value ?? '');
    };
    show(renderMermaidPreview('mermaid', content, show));
    return new Promise<HTMLElement>((resolve) => {
      new MutationObserver((_, observer) => {
        if (!container.querySelector('svg, .pele-error')) return;
        observer.disconnect();
        resolve(container);
      }).observe(container, { childList: true, subtree: true });
    });
  }

  it('renders the diagram inline without links', async () => {
    const el = await preview(
      'flowchart TD\n  A[Start] --> B[Next]\n  click A href "https://example.com"'
    );
    expect(el.querySelector('svg')).not.toBeNull();
    expect(el.textContent).toContain('Start');
    expect(el.querySelector('a')).toBeNull();
  });

  it('shows a parse error as text', async () => {
    const el = await preview(
      'flowchart TD\n  A --> <img src=x onerror=alert(1)>'
    );
    expect(el.querySelector('.pele-error')?.textContent).toContain('line 2');
    expect(el.querySelector('img')).toBeNull();
  });
});
