#[cxx_qt::bridge]
pub mod qobject {
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(i32, count)]
        type Counter = super::CounterRust;

        #[qsignal]
        fn stepped(self: Pin<&mut Self>, previous: i32);

        #[qinvokable]
        fn add(self: Pin<&mut Self>, step: i32);
    }
}

use core::pin::Pin;

#[derive(Default)]
pub struct CounterRust {
    count: i32,
}

impl qobject::Counter {
    pub fn add(mut self: Pin<&mut Self>, step: i32) {
        let previous = *self.count();
        self.as_mut().set_count(previous.saturating_add(step));
        self.stepped(previous);
    }
}
