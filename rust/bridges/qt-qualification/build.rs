use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    CxxQtBuilder::new_qml_module(
        QmlModule::new("Hikari.QtQualification")
            .qml_file("qml/QualificationView.qml")
            .depend("QtQuick"),
    )
    .files(["src/counter.rs", "src/rows.rs"])
    .qt_module("Quick")
    .build();
}
