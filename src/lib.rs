//! Unofficial support for GMMK keyboards, currently the GMMK 3 HE family. `protocol`, `lighting` and `models` do no I/O;
//! only `device` touches hardware.
pub mod device;
pub mod lighting;
pub mod models;
pub mod protocol;
