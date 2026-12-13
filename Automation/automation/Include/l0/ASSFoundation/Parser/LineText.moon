return (ASS, ASSFInst, yutilsMissingMsg, createASSClass, Functional, LineCollection, Line, logger, SubInspector, Yutils) ->
  {:list, :math, :string, :table, :unicode, :util, :re } = Functional

  class LineText
    insertContentSections = (str, sections, sectCnt, drawingState) ->
      if drawingState.value == 0
        sections[sectCnt+1], sectCnt = ASS.Section.Text(str), sectCnt + 1
      else
        sections[sectCnt+1] = ASS.Section.Drawing{:str, scale: drawingState}
        if sections[sectCnt+1].junk
          sections[sectCnt+2], sectCnt = sections[sectCnt+1].junk, sectCnt + 2
        else sectCnt = sectCnt + 1
      return sectCnt

    @getSections = (line) =>
      text = line.text
      len = #text
      return {} if len == 0
      ovrStart = text\find "{", 1, true
      ovrEnd = ovrStart and text\find "}", ovrStart + 1, true
      unless ovrEnd
        return {ASS.Section.Text(text)}

      sections = {}
      i, sectCnt, drawingState = 1, 0, ASS\createTag "drawing", 0
      while i <= len
        if ovrEnd
          if ovrStart > i
            substr = text\sub i, ovrStart-1
            sectCnt = insertContentSections substr, sections, sectCnt, drawingState

          tagSection = ASS.Parser.Sections\getTagOrCommentSection text\sub ovrStart+1, ovrEnd-1
          -- remove drawing tags from tag sections so we don't have to keep state in sync with ASSSection.Drawing
          if tagSection.class == ASS.Section.Tag
            hasDrawing = false
            stags = tagSection.tags
            for ti = 1, #stags
              if stags[ti].__tag.name == "drawing"
                hasDrawing = true
                break
            if hasDrawing
              drawingTags, drawingTagCnt = tagSection\removeTags "drawing"
              if #tagSection.tags == 0 and drawingTagCnt > 0
                tagSection = nil

              drawingState = drawingTags[drawingTagCnt] or drawingState

          if tagSection
            sections[sectCnt+1], sectCnt = tagSection, sectCnt + 1

          i = ovrEnd + 1
          if i <= len
            ovrStart = text\find "{", i, true
            ovrEnd = ovrStart and text\find "}", ovrStart + 1, true
        else
          insertContentSections text\sub(i), sections, sectCnt, drawingState
          break

      return sections

    setmt = setmetatable

    @getLineContents = (line) =>
      if line and line.__class == Line
        text = line.text
        len = #text
        if len > 0 and not text\find "{", 1, true
          sect = setmt {__tag: {}, value: text, index: 1}, ASS.Section.Text
          pc = line.parentCollection
          if pc
            sub = pc.sub
            styles = pc.styles
            if sub and ASSFInst.cache.lastSub != sub
              return ASS.LineContents line, {sect}, false
            ASSFInst.cache.lastParentCollection = pc
            ASSFInst.cache.lastStyles = styles
            lc = setmt {
              __tag: {}
              sub: sub
              styles: styles
              scriptInfo: pc.meta
              line: line
              sections: {sect}
            }, ASS.LineContents
            sect.parent = lc
            return lc
      ASS.LineContents line, @getSections(line), false
