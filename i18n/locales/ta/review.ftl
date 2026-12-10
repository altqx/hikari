review-text =
    { $count ->
        [one] { $arg1 }: { $count }
       *[other] { $arg1 }: { $count }
    }

review-restore-checkpoint = சோதனைப்புள்ளியை மீட்டமை

review-sub-agent = துணை முகவர் { $arg1 }

review-you-changed-line-s-after =
    { $count ->
        [one] இந்த மாற்றத்துக்குப் பிறகு { $count } வரியை மாற்றினீர்கள். செயல்தவிர்த்தால் முழு மாற்றமும் AI-க்கு முந்தைய நிலைக்குத் திரும்பும், உங்கள் திருத்தங்கள் நீக்கப்படும்.
       *[other] இந்த மாற்றத்துக்குப் பிறகு { $count } வரிகளை மாற்றினீர்கள். செயல்தவிர்த்தால் முழு மாற்றமும் AI-க்கு முந்தைய நிலைக்குத் திரும்பும், உங்கள் திருத்தங்கள் நீக்கப்படும்.
    }

review-sub-agents = துணை முகவர்கள்: { $arg1 }

review-keeps-or-undoes-the-ai = AI இன் மாற்றங்களைத் தக்கவைக்கிறது அல்லது செயல்தவிர்க்கிறது

review-keeps-the-ai-s-change = இந்த வரியில் AI செய்த மாற்றத்தைத் தக்கவைக்கிறது

review-undoes-the-ai-s-change = இந்த வரியில் AI செய்த மாற்றத்தைச் செயல்தவிர்க்கிறது

review-goes-to-the-next-line = AI மாற்றம் உள்ள அடுத்த வரிக்குச் செல்கிறது

review-goes-to-the-previous-line = AI மாற்றம் உள்ள முந்தைய வரிக்குச் செல்கிறது

review-keeps-every-waiting-ai-change = காத்திருக்கும் எல்லா AI மாற்றங்களையும் தக்கவைக்கிறது

review-undoes-every-waiting-ai-change = காத்திருக்கும் எல்லா AI மாற்றங்களையும் செயல்தவிர்க்கிறது

review-shows-the-review-panel = மதிப்பாய்வு பலகத்தைக் காட்டுகிறது
