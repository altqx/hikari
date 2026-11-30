#pragma once

#include <QString>
#include <QStringList>

#include <cstddef>
#include <memory>
#include <vector>

namespace hikari::app {

struct AttachmentFile {
    QString name; // the file's own name; attaching gives a font Aegisub's "_0" name
    std::shared_ptr<const std::vector<std::byte>> bytes;
};

// What to tell the user before attaching `files` beside `attachedBytes` already attached:
// a file over 10 MB, a total over 50 MB, and (fonts) a licence that restricts embedding.
QStringList attachmentWarnings(bool fonts, qint64 attachedBytes, const std::vector<AttachmentFile> &files);

}
