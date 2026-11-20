extern crate alloc;

#[path = "../../../source/crates/servers/vfs/src/filedes.rs"]
pub mod filedes;
#[path = "../../../source/crates/servers/vfs/src/pipe.rs"]
pub mod pipe;
#[path = "../../../source/crates/servers/vfs/src/vnode.rs"]
pub mod vnode;

pub mod select {
    #[derive(Debug, PartialEq, Eq)]
    pub enum SelectEvent {
        Read,
        Write,
    }

    pub static EVENTS: spin::Mutex<Vec<(u16, SelectEvent)>> = spin::Mutex::new(Vec::new());

    pub fn notify_vnode(vnode: u16, event: SelectEvent) {
        EVENTS.lock().push((vnode, event));
    }
}

#[test]
fn last_writer_exposes_eof_and_last_reader_exposes_broken_pipe() {
    use select::SelectEvent::{Read, Write};

    pipe::init();
    let index = pipe::alloc().unwrap();
    pipe::set_vnodes(index, 0, 1);
    pipe::add_reader(index);
    pipe::add_writer(index);
    pipe::add_writer(index);

    assert!(!pipe::can_read(index));
    pipe::close_write_end(index);
    assert!(select::EVENTS.lock().is_empty());
    assert_eq!(pipe::write(index, b"x"), 1);
    assert_eq!(select::EVENTS.lock().pop(), Some((0, Read)));
    pipe::close_write_end(index);
    assert_eq!(select::EVENTS.lock().pop(), Some((0, Read)));
    let mut byte = [0];
    assert_eq!(pipe::pipe_read_with_suspend(0, 1, &mut byte, true), Ok(1));
    assert_eq!(&byte, b"x");
    assert!(pipe::can_read(index));
    assert_eq!(pipe::pipe_read_with_suspend(0, 1, &mut byte, true), Ok(0));

    pipe::close_read_end(index);
    assert_eq!(select::EVENTS.lock().pop(), Some((1, Write)));
    assert_eq!(pipe::pipe_write_with_suspend(1, 1, b"x", true), Err(common::Error::Pipe));
}
