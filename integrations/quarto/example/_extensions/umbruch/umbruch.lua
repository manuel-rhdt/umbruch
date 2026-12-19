-- Filters that adapt Pandoc's document to what Umbruch can do beyond a browser.

-- Footnotes: a Pandoc note becomes an inline element with `float: footnote` (umbruch.css), so
-- Umbruch sets it at the foot of the page that has the call, as in a printed book, instead of
-- Pandoc's list of endnotes.
function Note(note)
  local parts = {}
  for _, block in ipairs(note.content) do
    local html = pandoc.write(pandoc.Pandoc({ block }), "html5")
    -- A paragraph stays inline: the note is a span.
    html = html:gsub("^%s*<p>", ""):gsub("</p>%s*$", "")
    parts[#parts + 1] = html
  end
  return pandoc.RawInline("html", '<span class="footnote">' .. table.concat(parts, " ") .. "</span>")
end

-- Quarto's book filters put the section number into the heading as a span, and Pandoc writes
-- its own for `number-sections`: drop the span of Quarto, and the space after it.
function Header(h)
  local out, changed = pandoc.List(), false
  local skip_space = false
  for _, inline in ipairs(h.content) do
    if inline.t == "Span" and inline.classes:includes("header-section-number") then
      changed, skip_space = true, true
    elseif skip_space and inline.t == "Space" then
      skip_space = false
    else
      skip_space = false
      out:insert(inline)
    end
  end
  if changed then
    h.content = out
    return h
  end
end

-- Books: Quarto's book metadata marks the document as a book; its chapters are page groups
-- (umbruch-book.css). The rules are added as a style element at the start of the body.
function Pandoc(doc)
  if doc.meta.book == nil then
    return nil
  end
  local path = PANDOC_SCRIPT_FILE:match("^(.*)[/\\]") or "."
  local f = io.open(path .. "/umbruch-book.css", "r")
  if f == nil then
    return nil
  end
  local css = f:read("a")
  f:close()
  table.insert(doc.blocks, 1, pandoc.RawBlock("html", "<style>\n" .. css .. "</style>"))
  return doc
end
