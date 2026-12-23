//! Unofficial support for GMMK keyboards, currently the GMMK 3 HE family. `protocol`, `lighting`, `actuation` and `models` do no I/O;
//! only `device` touches hardware, and only `saved` keeps a file.
pub mod actuation;
pub mod device;
pub mod lighting;
pub mod models;
pub mod protocol;
pub mod saved;
