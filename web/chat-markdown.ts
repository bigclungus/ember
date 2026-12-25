import { lexer, type MarkedToken, type Token } from 'marked';

// Only create known elements. HTML remains literal and no remote images load.
export function markdown(
  host: HTMLElement,
  source: string,
  codeBlock: (parent: HTMLElement, text: string, language: string) => void,
) {
  function render(parent: HTMLElement, tokens: Token[]) {
    function add(tag: string) {
      const node = document.createElement(tag);
      parent.append(node);
      return node;
    }
    for (const t of tokens as MarkedToken[]) {
      switch (t.type) {
        case 'space': case 'def': break;
        case 'text':
          if (t.tokens) render(parent, t.tokens);
          else parent.append(t.text);
          break;
        case 'escape': case 'html': case 'image':
          parent.append(t.text);
          break;
        case 'br': case 'hr': add(t.type); break;
        case 'checkbox': parent.append(t.checked ? '☑ ' : '☐ '); break;
        case 'codespan': add('code').textContent = t.text; break;
        case 'code': codeBlock(parent, t.text, t.lang?.split(/\s/)[0] || 'code'); break;
        case 'heading': render(add('h' + t.depth), t.tokens); break;
        case 'paragraph': render(add('p'), t.tokens); break;
        case 'strong': case 'em': case 'del': case 'blockquote':
          render(add(t.type), t.tokens);
          break;
        case 'link': {
          let url: URL | undefined;
          try { url = new URL(t.href); } catch { /* Leave malformed links as text. */ }
          if (!url || !['https:', 'http:'].includes(url.protocol) || url.username || url.password) {
            render(parent, t.tokens);
            break;
          }
          const a = add('a') as HTMLAnchorElement;
          a.href = url.href;
          a.rel = 'noopener noreferrer';
          a.target = '_blank';
          a.title = url.href;
          render(a, t.tokens);
          break;
        }
        case 'list': {
          const list = add(t.ordered ? 'ol' : 'ul');
          if (t.ordered) list.setAttribute('start', String(t.start));
          render(list, t.items);
          break;
        }
        case 'list_item': render(add('li'), t.tokens); break;
        case 'table': {
          const wrap = add('div');
          wrap.className = 'table-scroll';
          const table = document.createElement('table');
          wrap.append(table);
          for (const cells of [t.header, ...t.rows]) {
            const row = table.insertRow();
            for (const cell of cells) {
              const td = document.createElement(cell.header ? 'th' : 'td');
              td.style.textAlign = cell.align || 'left';
              row.append(td);
              render(td, cell.tokens);
            }
          }
          break;
        }
      }
    }
  }
  host.replaceChildren();
  host.classList.add('markdown');
  try {
    render(host, lexer(source, { gfm: true }));
  } catch {
    host.classList.remove('markdown');
    host.textContent = source;
  }
}
