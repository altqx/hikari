#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++Qt" {
        include!(<QtCore/QAbstractListModel>);
        #[qobject]
        type QAbstractListModel;
    }

    unsafe extern "C++" {
        include!("cxx-qt-lib/qbytearray.h");
        type QByteArray = cxx_qt_lib::QByteArray;
        include!("cxx-qt-lib/qhash.h");
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qmodelindex.h");
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[base = QAbstractListModel]
        type Rows = super::RowsRust;

        #[qinvokable]
        fn append(self: Pin<&mut Self>, label: &QString);

        #[qinvokable]
        #[cxx_override]
        fn data(self: &Self, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Self) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Self, parent: &QModelIndex) -> i32;
    }

    extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Rows>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );

        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Rows>);
    }
}

use core::pin::Pin;
use cxx_qt::CxxQtType;
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};

const LABEL_ROLE: i32 = 0x0100;

#[derive(Default)]
pub struct RowsRust {
    labels: Vec<QString>,
}

impl qobject::Rows {
    pub fn append(mut self: Pin<&mut Self>, label: &QString) {
        let row = i32::try_from(self.labels.len()).unwrap_or(i32::MAX);
        // SAFETY: the matching endInsertRows follows once the row is stored, as Qt requires.
        unsafe {
            self.as_mut()
                .begin_insert_rows(&QModelIndex::default(), row, row)
        };
        self.as_mut().rust_mut().labels.push(label.clone());
        // SAFETY: closes the beginInsertRows above.
        unsafe { self.as_mut().end_insert_rows() };
    }

    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        match (role, row.and_then(|row| self.labels.get(row))) {
            (LABEL_ROLE, Some(label)) => QVariant::from(label),
            _ => QVariant::default(),
        }
    }

    pub fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        roles.insert(LABEL_ROLE, QByteArray::from("label"));
        roles
    }

    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        i32::try_from(self.labels.len()).unwrap_or(i32::MAX)
    }
}
