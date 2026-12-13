return (ASS, ASSFInst, yutilsMissingMsg, createASSClass, Functional, LineCollection, Line, logger, SubInspector, Yutils) ->
  {:list, :math, :string, :table, :unicode, :util, :re } = Functional
  Transform = createASSClass "Transform", ASS.Tag.Base, {"tags", "startTime", "endTime", "accel"}, {ASS.Section.Tag, ASS.Time, ASS.Time, ASS.Number}

  msgs = {
    changeTagType: {
      invalidTransformSignature: "invalid transform signature '%s'."
    }
    getTagParams: {
      transformStartTimeGreaterEndTime: "transform start time must not be greater than the end time, got %d <= %d."
    }
  }

  Transform.new = (args) =>
    @readProps args
    signature = @__tag.signature
    if type(args.raw) == "table"
      raw = args.raw
      local tags, t1, t2, accel
      if signature == "time"
        t1, t2, tags, accel = tonumber(raw[1]) or 0, tonumber(raw[2]) or 0, raw[3] or "", 1
      elseif signature == "default"
        t1, t2, accel, tags = tonumber(raw[1]) or 0, tonumber(raw[2]) or 0, tonumber(raw[3]) or 1, raw[4] or ""
      elseif signature == "accel"
        t1, t2, accel, tags = 0, 0, tonumber(raw[1]) or 1, raw[2] or ""
      elseif signature == "simple"
        t1, t2, accel, tags = 0, 0, 1, raw[1] or ""
      if tags != nil and accel >= 0
        @tags = ASS.Section.Tag tags, args.transformableOnly
        @accel = ASS.Number accel
        @accel.__tag.positive = true
        @startTime = ASS.Time t1
        @endTime = ASS.Time t2
        return @

    if args.raw
      r = {}
      switch signature
        when "accel" then r[1], r[4] = args.raw[2], args.raw[1] -- \t(<accel>,<style modifiers>)
        when "default" then r[1], r[2], r[3], r[4] = args.raw[4], args.raw[1], args.raw[2], args.raw[3] -- \t(<t1>,<t2>,<accel>,<style modifiers>)
        when "time" then r[1], r[2], r[3] = args.raw[3], args.raw[1], args.raw[2] -- \t(<t1>,<t2>,<style modifiers>)
        else r = args.raw
      args.raw = r

    tags, startTime, endTime, accel = unpack @getArgs args, {"", 0, 0, 1}, true

    @tags = ASS.Section.Tag tags, args.transformableOnly
    @accel = if type(accel) == "number" and accel >= 0
      n = ASS.Number accel
      n.__tag.positive = true
      n
    else
      ASS.Number {accel, tagProps: {positive: true}}
    @startTime = if type(startTime) == "number" then ASS.Time(startTime) else ASS.Time {startTime}
    @endTime = if type(endTime) == "number" then ASS.Time(endTime) else ASS.Time {endTime}
    return @

  Transform.changeTagType = (signature) =>
    if signature
      logger\assert ASS.tagMap.transform.signatures[signature], msgs.changeTagType.invalidTransformSignature, tostring signature
      @__tag.signature, @__tag.typeLocked = signature, true
    else
      noTime = @startTime\equal(0) and @endTime\equal 0
      @__tag.signature = @accel\equal(1) and (noTime and "simple" or "time") or noTime and "accel" or "default"
      @__tag.typeLocked = false

    return @__tag.signature, @__tag.typeLocked

  Transform.getSignature = =>
    unless @__tag.typeLocked
      noTime = @startTime\equal(0) and @endTime\equal 0
      @__tag.signature = @accel\equal(1) and (noTime and "simple" or "time") or noTime and "accel" or "default"

    return @__tag.signature or "default"

  Transform.getTagParams = =>
    signature = @getSignature!
    t1, t2 = @startTime\getTagParams!, @endTime\getTagParams!

    logger\assert t1 <= t2 or t2 == 0, msgs.getTagParams.transformStartTimeGreaterEndTime, t1, t2
    return switch signature
      when "simple" then @tags\getString!
      when "accel" then @accel\getTagParams!, @tags\getString! -- \t(<accel>,<style modifiers>)
      when "time" then t1, t2, @tags\getString! -- \t(<t1>,<t2>,<style modifiers>)
      when "default" then t1, t2, @accel\getTagParams!, @tags\getString! -- \t(<t1>,<t2>,<accel>,<style modifiers>)
      else logger\error msgs.changeTagType.invalidTransformSignature, tostring signature

  return Transform
