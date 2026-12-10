node-effects-bypassed-passes-nothing-through = “{ $arg1 }” தவிர்க்கப்பட்டது: எதையும் கடத்தவில்லை

node-effects-bypassed-passes-through = “{ $arg1 }” தவிர்க்கப்பட்டது: { $arg2 }-ஐ அப்படியே கடத்துகிறது

node-effects-minimap = சிறு வரைபடம்

node-effects-undo = செயல்தவிர்

node-effects-that-node-doesn-t-fit = அந்தக் கணு இந்த இணைப்புக் கம்பியில் பொருந்தாது.

# The title a new frame on the node graph gets
node-effects-frame = சட்டகம்

node-effects-bypassed = தவிர்க்கப்பட்டது

node-effects-zoom-out = சிறிதாக்கு

node-effects-reset-to-100 = 100 %க்கு மீட்டமை

node-effects-zoom-in = பெரிதாக்கு

# Details of the Lua trust bar: the id of the graph's Lua node, e.g. "In this graph, Lua code runs in the node “sweep”."
node-effects-in-this-graph-lua-code-8ac53922 = இந்த வரைபடத்தில், “{ $arg1 }” என்ற முனையில் Lua குறியீடு இயங்குகிறது.

# Details of the Lua trust bar: the ids of the graph's Lua nodes, joined by ”, “ as in "the nodes “sweep”, “glow”."
node-effects-in-this-graph-lua-code-c723fa3c = இந்த வரைபடத்தில், “{ $arg1 }” என்ற முனைகளில் Lua குறியீடு இயங்குகிறது.

node-effects-applying-node-effect = நோட் விளைவைப் பயன்படுத்துகிறது…

# While Apply runs: %1 the Lines done so far, %n all the Lines it runs on
node-effects-applying-node-effect-of-line =
    { $count ->
        [one] நோட் விளைவைப் பயன்படுத்துகிறது · { $count } வரியில் { $arg1 }
       *[other] நோட் விளைவைப் பயன்படுத்துகிறது · { $count } வரிகளில் { $arg1 }
    }

# While Apply runs: %1 the karaoke Lines done so far, %n all the karaoke Lines it runs on
node-effects-applying-node-effect-of-karaoke =
    { $count ->
        [one] நோட் விளைவைப் பயன்படுத்துகிறது · { $count } கரோக்கி வரியில் { $arg1 }
       *[other] நோட் விளைவைப் பயன்படுத்துகிறது · { $count } கரோக்கி வரிகளில் { $arg1 }
    }

node-effects-stop = நிறுத்து

node-effects-node-name = கணுவின் பெயர்

node-effects-insert-a-node-here-d7b7673c = இங்கே ஒரு கணுவைச் செருகு

node-effects-tags = குறிச்சொற்கள்

node-effects-all = அனைத்தும்

node-effects-maths = கணிதம்

node-effects-snippets-3f1ec35a = துணுக்குகள்

node-effects-plugins = செருகுநிரல்கள்

node-effects-this-project = இந்தத் திட்டப்பணி

node-effects-yours = உங்களுடையவை

node-effects-snippets-cae914be = துணுக்குகள் · { $arg1 }

# Over the Add node list when inserting into a wire: "Nodes that fit sweep › colour → pop › colour"
node-effects-nodes-that-fit = { $arg1 } › { $arg2 } → { $arg3 } › { $arg4 } க்குப் பொருந்தும் கணுக்கள்

# After a snippet's name in the Add node list, under a heading that already names its library
node-effects-snippet-108a97f0 = துணுக்கு

# After a snippet's name in the Add node list: "Yours · snippet"
node-effects-snippet-7f2dbff2 = { $arg1 } · துணுக்கு

# After a plugin node's name in the Add node list: "Tags · plugin Sparkle"
node-effects-plugin = { $arg1 } · { $arg2 } செருகுநிரல்

# After a node found only by its description in the Add node list: "Units · in its description"
node-effects-in-its-description = { $arg1 } · அதன் விளக்கத்தில்

node-effects-search-nodes-that-fit = பொருந்தும் கணுக்களைத் தேடு

node-effects-search-nodes-snippets-and-plugins = கணுக்கள், துணுக்குகள், செருகுநிரல்கள் ஆகியவற்றைத் தேடு

node-effects-wired-from = { $arg1 } › { $arg2 } இலிருந்து இணைக்கப்பட்டது

node-effects-inserts-between-and = { $arg1 } › { $arg2 } க்கும் { $arg3 } › { $arg4 } க்கும் இடையே செருகும்

node-effects-result-s-tab-next-category =
    { $count ->
        [one] { $count } முடிவு · Tab: அடுத்த வகை
       *[other] { $count } முடிவுகள் · Tab: அடுத்த வகை
    }

node-effects-adds-at-the-pointer = சுட்டியின் இடத்தில் சேர்க்கும்

node-effects-adds-at-the-centre = மையத்தில் சேர்க்கும்

node-effects-no-node-fits-this-wire = இந்தக் கம்பிக்கு எந்தக் கணுவும் பொருந்தவில்லை.

node-effects-move = நகர்த்து

node-effects-add = சேர்

node-effects-add-and-keep-open = சேர்த்துத் திறந்தே வை

node-effects-close-1793b949 = மூடு

node-effects-nodes-927e4992 =
    { $count ->
        [one] { $count } { $arg1 } கணு
       *[other] { $count } { $arg1 } கணுக்கள்
    }

node-effects-drag-a-value-to-change = மதிப்பை மாற்ற அதை இழுக்கவும் · நுண்ணிய படிகளுக்கு Shift

node-effects-wired = இணைக்கப்பட்டவை

# The Node panel's heading for the values from the last preview run on a line
node-effects-on-line = வரி { $arg1 } இல்

node-effects-from-the-last-run-a = கடைசி இயக்கத்திலிருந்து · ஒரு வரிக்கு { $arg1 }

# An output's wires in the Node panel: "→ fade › tags, emit › tags"
node-effects-text-8288c105 = → { $arg1 }

node-effects-selection = தேர்வு

# A node's port in a heading: "pop › scale"
node-effects-text-0a130562 = { $arg1 } › { $arg2 }

node-effects-copy-a99274c1 = நகலெடு

node-effects-cut = வெட்டு

node-effects-disconnect-all = அனைத்தையும் துண்டி

node-effects-bypass = தவிர்

node-effects-collapse = சுருக்கு

node-effects-group = குழுவாக்கு

node-effects-put-in-a-frame = சட்டகத்தில் இடு

# Opens the user guide at the node's page: About “Transform”
node-effects-about = “{ $arg1 }” பற்றி

node-effects-delete = நீக்கு

node-effects-add-node-3cc62b1b = கணுவைச் சேர்…

node-effects-paste = ஒட்டு

node-effects-select-all = அனைத்தையும் தெரிவுசெய்

node-effects-add-a-frame = சட்டகத்தைச் சேர்

node-effects-fit-the-graph = வரைபடத்தைப் பொருத்து

node-effects-zoom-to-100 = பெரிதாக்கம் 100 %

# A wire's menu heading: "sweep › colour → pop › colour"
node-effects-text-6294ebef = { $arg1 } → { $arg2 }

node-effects-insert-a-node-here-7c43d2c9 = இங்கே ஒரு கணுவைச் செருகு…

node-effects-add-a-reroute-point = திசைமாற்றுப் புள்ளியைச் சேர்

# A port's menu heading: "pop › scale · Number"
node-effects-text-185ea33c = { $arg1 } · { $arg2 }

node-effects-connect-to = இதனுடன் இணை…

node-effects-connect-from = இதிலிருந்து இணை…

# Sets an input's field back to its default: "Reset to 100"
node-effects-reset-to = { $arg1 } க்கு மீட்டமை

# A check row in an input's menu: edit the input's value on the node's card
node-effects-show-on-the-node = கணுவில் காட்டு

node-effects-search-inputs = உள்ளீடுகளைத் தேடு

node-effects-search-outputs = வெளியீடுகளைத் தேடு

node-effects-no-input-can-take-this = இந்த வெளியீட்டை எந்த உள்ளீடும் ஏற்க முடியாது.

node-effects-no-output-can-feed-this = இந்த உள்ளீட்டுக்கு எந்த வெளியீடும் தர முடியாது.

# Removes the frame but keeps the nodes in it
node-effects-delete-the-frame = சட்டகத்தை நீக்கு

node-effects-values-from-the-last-run = கடைசி இயக்கத்தின் மதிப்புகள் ஒரு நேரத்தில் ஒரு கணுவுக்கு மட்டுமே காட்டப்படும்.

node-effects-problems-266ce18e = சிக்கல்கள்

node-effects-mixed = கலவை

# Read out by screen readers for a Node panel field whose value isn't the node's default
node-effects-changed-from-the-default = இயல்புநிலையிலிருந்து மாற்றப்பட்டது

node-effects-reset-to-the-default = இயல்புநிலைக்கு மீட்டமை

# Selects and centres the node a wired input comes from
node-effects-go-to = “{ $arg1 }” க்குச் செல்

node-effects-default = இயல்புநிலை

# The axis after a point's coordinate in the Node panel
node-effects-x = x

node-effects-y = y

node-effects-pick-on-the-video = வீடியோவில் தேர்ந்தெடு

# A field's range in the Node panel, and the refusal of a smaller value: "At least 1"
node-effects-at-least = குறைந்தது { $arg1 }

# A field's range in the Node panel, and the refusal of a larger value: "At most 400"
node-effects-at-most = அதிகபட்சம் { $arg1 }

# A refused value in the Node panel: "Between 10 and 400"
node-effects-between-and = { $arg1 } முதல் { $arg2 } வரை

# A unit after a number in the Node panel: pixels
node-effects-px = px

node-effects-enter-a-number = ஓர் எண்ணை உள்ளிடவும்

node-effects-enter-x-and-y-as = X, Y ஐ எண்களாக உள்ளிடவும்

node-effects-enter-a-colour-as-rrggbb = வண்ணத்தை #RRGGBB ஆக உள்ளிடவும்

node-effects-enter-a-name = ஒரு பெயரை உள்ளிடவும்

node-effects-use-only-letters-digits-and = எழுத்துகள், இலக்கங்கள், _ மற்றும் - ஆகியவற்றை மட்டும் பயன்படுத்தவும்

# A refused node name: “fade” is the name another node has
node-effects-another-node-is-called = “{ $arg1 }” என்ற பெயரில் வேறொரு கணு ஏற்கெனவே உள்ளது.

# Writes the PlayRes the preview uses into a file that has none; %1×%2 is the size
node-effects-set-to = { $arg1 }×{ $arg2 } ஆக அமை

node-effects-nothing-runs-until-you-trust = கோப்பின் Lua-வை நீங்கள் நம்பும் வரை எதுவும் இயங்காது: மேலே உள்ள அறிவிப்பில் முன்னோட்டம் என்பதைத் தேர்வுசெய்யவும்.

node-effects-chosen-line-s =
    { $count ->
        [one] { $count } தேர்வுசெய்த வரி
       *[other] { $count } தேர்வுசெய்த வரிகள்
    }

# References the file keeps to chosen Lines that match no Line any more
node-effects-chosen-line-s-weren-t =
    { $count ->
        [one] தேர்வுசெய்த { $count } வரி கிடைக்கவில்லை
       *[other] தேர்வுசெய்த { $count } வரிகள் கிடைக்கவில்லை
    }

node-effects-text-actor-or-time = உரை, நடிகர் அல்லது நேரம்

node-effects-chosen = தேர்வுசெய்தவை

node-effects-show = காட்டு

# Ticks every Line of the Style the list shows, such as "Choose all Sign"
node-effects-choose-all-766aaa84 = அனைத்தையும் தேர்வுசெய்

node-effects-choose-all-8a2a5b8c = { $arg1 } அனைத்தையும் தேர்வுசெய்

node-effects-clear = அழி

node-effects-use-the-grid-s-selection = கட்டத்தின் தேர்வைப் பயன்படுத்து

node-effects-line-1024d166 = வரி { $arg1 }

node-effects-rename-194fe08b = மறுபெயரிடு…

node-effects-replace-in-this-project-s = இந்தத் திட்டப்பணியின் நூலகத்தில் உள்ள “{ $arg1 }” ஐ மாற்றவா?

node-effects-replace-in-your-library = உங்கள் நூலகத்தில் உள்ள “{ $arg1 }” ஐ மாற்றவா?

node-effects-replace = மாற்று

# Opens Source lines; %n is how many Lines the graph runs on
node-effects-sources-chosen-line-s =
    { $count ->
        [one] மூலங்கள்: { $count } தேர்வுசெய்த வரி
       *[other] மூலங்கள்: { $count } தேர்வுசெய்த வரிகள்
    }

node-effects-the-file-changed-while-applying = பயன்படுத்தும்போது கோப்பு மாறியது; எதுவும் மாற்றப்படவில்லை.

node-effects-apply-again = மீண்டும் பயன்படுத்து

node-effects-apply-to-the-chosen-lines = தேர்வுசெய்த வரிகளுக்குப் பயன்படுத்து

node-effects-keeps-a-copy-in-the = திட்டப்பணியைத் திறக்கும் அனைவருக்காகவும், திட்டப்பணியின் .hikari கோப்புறையில் ஒரு நகலை வைத்திருக்கும்.

node-effects-runs-on-every-karaoke-line = தேர்வுசெய்யப்பட்டாலும் இல்லாவிட்டாலும், வரைபடத்தின் பாணியிலுள்ள ஒவ்வொரு கரோக்கி வரியிலும் இயங்கும்.

# Heads the node effects' problems list; %n is how many problems the graph has
node-effects-problem-s-apply-waits-until =
    { $count ->
        [one] { $count } சிக்கல் · சரிசெய்யும் வரை பயன்படுத்துதல் காத்திருக்கும்
       *[other] { $count } சிக்கல்கள் · சரிசெய்யும் வரை பயன்படுத்துதல் காத்திருக்கும்
    }

node-effects-more-options = மேலும் விருப்பங்கள்

node-effects-apply-to-the-line-at = இயக்க நிலையிலுள்ள வரிக்குப் பயன்படுத்து

node-effects-cancel = ரத்துசெய்

node-effects-rename-6e69cb43 = மறுபெயரிடு

# Over the video: the node effects' preview has no source line chosen, or none at the playhead; %1 is "Preview"
node-effects-no-source-line-here = { $arg1 } · இங்கே மூல வரி இல்லை

# Over the video: the node effects' preview waits until the file's Lua is trusted; %1 is "Preview"
node-effects-off-until-you-trust-this = இந்தக் கோப்பை நீங்கள் நம்பும் வரை { $arg1 } முடக்கப்பட்டுள்ளது

# Over the video: the graph has problems and no earlier run worked; %1 is "Preview"
node-effects-fix-the-problems-to-see = { $arg1 } · அதைப் பார்க்க சிக்கல்களைச் சரிசெய்யவும்

# Over the video: the file has no PlayRes, and Apply writes this size with the lines; %1 is "Preview", %2×%3 the size
node-effects-no-script-resolution-apply-sets = { $arg1 } · ச்கிரிப்ட் தெளிவுத்திறன் இல்லை · பயன்படுத்து { $arg2 }×{ $arg3 } ஆக அமைக்கும்

# Over the video: %1 is "Preview", then the node effects' preview of Line %2, %3 "not applied" or "last run that worked"
node-effects-line-570a0075 = { $arg1 } · வரி { $arg2 } · { $arg3 }

node-effects-gradient-strips = சாய்வு பட்டைகள்

node-effects-each-line-cut-into-eight = ஒவ்வொரு வரியும் எட்டு பட்டைகளாக வெட்டப்பட்டு, இளஞ்சிவப்பிலிருந்து நீலம் வரை வண்ணமிடப்படுகிறது.

node-effects-ring-of-copies = நகல்களின் வளையம்

node-effects-eight-copies-of-each-syllable = ஒவ்வொரு அசையும் பாடப்படும்போது, அதைச் சுற்றியுள்ள வட்டத்தில் எட்டு நகல்கள், ஒவ்வொன்றும் தன் இடத்துக்கு ஏற்பத் திரும்பியிருக்கும்.

node-effects-particle-burst = துகள் வெடிப்பு

node-effects-twelve-copies-of-each-syllable = ஒவ்வொரு அசையின் பன்னிரண்டு நகல்கள் அதைச் சுற்றியுள்ள சீரற்ற இடங்களுக்குப் பறந்து மங்குகின்றன.

node-effects-audio-pulse = ஒலித் துடிப்பு

node-effects-each-syllable-grows-with-how = ஒவ்வொரு அசையும் பாடப்படும்போது ஒலியின் உரத்தலுக்கு ஏற்பப் பெரிதாகிறது. ஒலி திறந்திருக்க வேண்டும்.

node-effects-deleted-node-s =
    { $count ->
        [one] { $count } கணு நீக்கப்பட்டது
       *[other] { $count } கணுக்கள் நீக்கப்பட்டன
    }

node-effects-deleted = “{ $arg1 }” நீக்கப்பட்டது

node-effects-deleted-and-its-line-s =
    { $count ->
        [one] “{ $arg1 }” மற்றும் அதன் { $count } வரி நீக்கப்பட்டன
       *[other] “{ $arg1 }” மற்றும் அதன் { $count } வரிகள் நீக்கப்பட்டன
    }

node-effects-step-down = ஒரு படி குறை

node-effects-step-up = ஒரு படி கூட்டு

node-effects-manage-library-db06d733 = நூலகத்தை நிர்வகி…

node-effects-manage-library-af352ef4 = நூலகத்தை நிர்வகி

node-effects-delete-from-the-library-83750e71 = நூலகத்திலிருந்து நீக்கு

node-effects-delete-from-the-library-691a8b98 = “{ $arg1 }” ஐ நூலகத்திலிருந்து நீக்கவா?

node-effects-files-that-use-it-keep = இதைப் பயன்படுத்தும் கோப்புகள் தங்கள் சொந்த நகலை வைத்திருக்கும்.

node-effects-this-project-already-has-rename = இந்தத் திட்டப்பணியில் “{ $arg1 }” ஏற்கெனவே உள்ளது. அவற்றில் ஒன்றை மறுபெயரிட்டு, பிறகு நகர்த்தவும்.

node-effects-yours-already-has-rename-one = உங்களுடையவற்றில் “{ $arg1 }” ஏற்கெனவே உள்ளது. அவற்றில் ஒன்றை மறுபெயரிட்டு, பிறகு நகர்த்தவும்.

node-effects-saved-graphs = சேமித்த கிராஃப்கள்

node-effects-move-to-yours = உங்களுடையவற்றுக்கு நகர்த்து

node-effects-move-to-project = திட்டப்பணிக்கு நகர்த்து

node-effects-close-6ea9454a = மூடு

node-effects-saved-to-this-project-s = இந்தத் திட்டப்பணியின் நூலகத்தில் சேமிக்கப்பட்டது

node-effects-saved-to-your-library = உங்கள் நூலகத்தில் சேமிக்கப்பட்டது

node-effects-another-graph-in-this-library = இந்த நூலகத்தில் அந்தப் பெயரில் வேறொரு கிராஃப் ஏற்கெனவே உள்ளது.

node-effects-saved-in-this-project-s =
    { $count ->
        [one] இந்தத் திட்டப்பணியின் நூலகத்தில் சேமிக்கப்பட்டது. அதன் { $count } கணு ஒரே குழுவாகச் சேர்க்கப்படும்.
       *[other] இந்தத் திட்டப்பணியின் நூலகத்தில் சேமிக்கப்பட்டது. அதன் { $count } கணுக்கள் ஒரே குழுவாகச் சேர்க்கப்படும்.
    }

node-effects-saved-in-your-library-its =
    { $count ->
        [one] உங்கள் நூலகத்தில் சேமிக்கப்பட்டது. அதன் { $count } கணு ஒரே குழுவாகச் சேர்க்கப்படும்.
       *[other] உங்கள் நூலகத்தில் சேமிக்கப்பட்டது. அதன் { $count } கணுக்கள் ஒரே குழுவாகச் சேர்க்கப்படும்.
    }

# %1 is the plugin's name
node-effects-from-the-plugin-its-node =
    { $count ->
        [one] { $arg1 } செருகுநிரலிலிருந்து ஒரு கிராஃப். அதன் { $count } கணு ஒரே குழுவாகச் சேர்க்கப்படும்.
       *[other] { $arg1 } செருகுநிரலிலிருந்து ஒரு கிராஃப். அதன் { $count } கணுக்கள் ஒரே குழுவாகச் சேர்க்கப்படும்.
    }

node-effects-frame-title = சட்டகத் தலைப்பு
