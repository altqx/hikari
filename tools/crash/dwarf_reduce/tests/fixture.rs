mod outer {
    use std::collections::BTreeMap;

    pub struct Table {
        pub rows: BTreeMap<String, Vec<i32>>,
    }

    impl Table {
        #[inline(never)]
        pub fn count(&self, key: &str) -> usize {
            self.rows.get(key).map_or(0, Vec::len)
        }

        pub fn each(&self, f: impl Fn(&str, i32) -> i32) -> i32 {
            self.rows
                .iter()
                .flat_map(|(key, row)| row.iter().map(move |value| (key, *value)))
                .map(|(key, value)| f(key, value))
                .sum()
        }
    }

    pub trait Shape {
        fn area(&self) -> f64;
    }

    pub struct Square(pub f64);

    impl Shape for Square {
        #[inline(never)]
        fn area(&self) -> f64 {
            self.0 * self.0
        }
    }
}

use outer::Shape;

#[inline(never)]
fn generic<T: std::fmt::Debug>(value: T) -> String {
    format!("{value:?}")
}

fn main() {
    let mut table = outer::Table {
        rows: Default::default(),
    };
    for (i, key) in std::env::args().enumerate() {
        table.rows.entry(key).or_default().push(i as i32);
    }
    let shapes: Vec<Box<dyn Shape>> = vec![Box::new(outer::Square(table.rows.len() as f64))];
    let area: f64 = shapes.iter().map(|shape| shape.area()).sum();
    println!(
        "{} {} {} {}",
        table.count("a"),
        table.each(|key, value| key.len() as i32 * value),
        generic((area, "x")),
        generic(vec![1u8; table.rows.len()])
    );
}
