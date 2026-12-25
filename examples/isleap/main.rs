//! Calls the Cinch library from Rust: `isleap` is an ordinary function of `i64` to `bool`.
fn main() {
    let leaps: Vec<i64> = (1890..=1912).filter(|&year| isleap::isleap(year)).collect();
    assert_eq!(leaps, [1892, 1896, 1904, 1908, 1912]);
    assert!(isleap::isleap(2000));
    assert!(isleap::leak_check());
    println!("rust: isleap gives {leaps:?} from 1890 to 1912");
}
