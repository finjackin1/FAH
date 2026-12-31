fn main() {
    slint_build::compile("ui/janela.slint").unwrap();
    // icon 1 = the program, 2 = gray for the tray
    winresource::WindowsResource::new().set_icon_with_id("dados/fah.ico", "1").set_icon_with_id("dados/fah-cinza.ico", "2")
        .set("ProductName", "FAH").set("FileDescription", "FAH").compile().unwrap();
}
