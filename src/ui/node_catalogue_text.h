#pragma once

#include "hikari/application/node_catalogue.h"

#include <QString>

#include <string>
#include <string_view>
#include <vector>

namespace hikari::ui {

// The node catalogue's names and summaries in the user's language ("HikariSub.Nodes").
QString nodeTitle(std::string_view type);
QString nodeSummary(std::string_view type);
QString nodeFieldSummary(std::string_view type, std::string_view field);
QString nodeCategoryTitle(std::string_view category);
// One line on what a Calculate operation does, for under its choice in the Node panel.
QString calculateNote(std::string_view op);
// The display label for a choice field's value, or empty when the raw value is shown.
QString choiceTitle(std::string_view type, std::string_view field, std::string_view value);

// Catalogue nodes, categories and fields ("type.field") whose text has no translation entry, or
// one that no longer matches the catalogue.
std::vector<std::string> untranslatedCatalogueText(const std::vector<application::NodeSpec> &catalogue);

}
