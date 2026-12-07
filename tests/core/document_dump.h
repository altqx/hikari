#pragma once

#include "hikari/core/document.h"

#include <span>
#include <string>

namespace hikari::core::testing {

// The canonical text form of a Document, as tests/fixtures/document-goldens/README.md defines it.
std::string dumpDocument(const Document &document, std::span<const Diagnostic> diagnostics = {});

}
