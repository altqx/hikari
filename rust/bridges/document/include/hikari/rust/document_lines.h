#pragma once

#include "hikari/core/line_record.h"
#include "rust/cxx.h"

#include <cstddef>
#include <cstdint>
#include <memory>

namespace hikari::rust::document {

struct LineFieldsView;
struct LineParts;

LineFieldsView line_view(const core::LineRecord &line);
::rust::Vec<std::uint8_t> line_outer_groups(const core::LineRecord &line);
std::size_t line_extra_count(const core::LineRecord &line);
::rust::Slice<const std::uint8_t> line_extra_key(const core::LineRecord &line, std::size_t index);
::rust::Slice<const std::uint8_t> line_extra_value(const core::LineRecord &line, std::size_t index);
std::shared_ptr<core::LineRecord> line_inserted_as(const core::LineRecord &line, std::uint64_t id, std::size_t offset);
std::size_t line_heap_bytes(const core::LineRecord &line);
std::shared_ptr<core::LineRecord> line_from_parts(const LineParts &parts);

}
