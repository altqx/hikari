#pragma once

#include "hikari/core/document.h"

#include "hikari-document-bridge/src/lib.rs.h"

namespace hikari::core {

// The Rust Document behind a core::Document, for the loader, the writer and the edit history.
struct DocumentCoreAccess {
    static Document adopt(::rust::Box<hikari::rust::document::DocumentCore> core);
    static const hikari::rust::document::DocumentCore &core(const Document &document);
    static ::rust::Box<hikari::rust::document::DocumentCore> clone(const Document &document);
    static ::rust::Box<hikari::rust::document::DocumentCore> take(Document &&document);
    // Frees the C++ read caches (Line pointers, section view); they are rebuilt on the next read.
    static void dropCaches(const Document &document);
};

}
