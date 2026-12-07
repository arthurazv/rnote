// Imports
use crate::RnPensSideBar;
use crate::canvaswrapper::RnCanvasWrapper;
use crate::{RnAppWindow, RnColorPicker, RnPenPicker, dialogs};
use core::time::Duration;
use gettextrs::gettext;
use gtk4::{
    CompositeTemplate, Overlay, ProgressBar, ScrolledWindow, Widget, gio, glib, glib::clone,
    prelude::*, subclass::prelude::*,
};
use rnote_compose::builders::ShapeBuilderType;
use rnote_engine::ext::GdkRGBAExt;
use rnote_engine::pens::PenStyle;
use rnote_engine::pens::pensconfig::shaperconfig::ShaperStyle;
use std::cell::{Cell, RefCell};
use tracing::error;

mod imp {
    use super::*;

    #[derive(Default, Debug, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/overlays.ui")]
    pub(crate) struct RnOverlays {
        pub(crate) progresspulses_active: Cell<usize>,
        pub(crate) progresspulse_id: RefCell<Option<glib::SourceId>>,
        pub(crate) diagram_bar_pinned: Cell<bool>,
        pub(crate) diagram_bar_updating: Cell<bool>,

        #[template_child]
        pub(crate) toolbar_overlay: TemplateChild<Overlay>,
        #[template_child]
        pub(crate) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(crate) progressbar: TemplateChild<ProgressBar>,
        #[template_child]
        pub(crate) penpicker: TemplateChild<RnPenPicker>,
        #[template_child]
        pub(crate) diagram_bar: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) diagram_rounded_rect_btn: TemplateChild<gtk4::ToggleButton>,
        #[template_child]
        pub(crate) diagram_rect_btn: TemplateChild<gtk4::ToggleButton>,
        #[template_child]
        pub(crate) diagram_diamond_btn: TemplateChild<gtk4::ToggleButton>,
        #[template_child]
        pub(crate) diagram_ellipse_btn: TemplateChild<gtk4::ToggleButton>,
        #[template_child]
        pub(crate) diagram_arrow_btn: TemplateChild<gtk4::ToggleButton>,
        #[template_child]
        pub(crate) diagram_line_btn: TemplateChild<gtk4::ToggleButton>,
        #[template_child]
        pub(crate) diagram_rough_toggle: TemplateChild<gtk4::ToggleButton>,
        #[template_child]
        pub(crate) colorpicker: TemplateChild<RnColorPicker>,
        #[template_child]
        pub(crate) tabview: TemplateChild<adw::TabView>,
        #[template_child]
        pub(crate) sidebar_box: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) sidebar_scroller: TemplateChild<ScrolledWindow>,
        #[template_child]
        pub(crate) penssidebar: TemplateChild<RnPensSideBar>,
        #[template_child]
        pub(crate) search_box: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) search_entry: TemplateChild<gtk4::SearchEntry>,
        #[template_child]
        pub(crate) search_counter: TemplateChild<gtk4::Label>,
        #[template_child]
        pub(crate) search_prev_btn: TemplateChild<gtk4::Button>,
        #[template_child]
        pub(crate) search_next_btn: TemplateChild<gtk4::Button>,
        #[template_child]
        pub(crate) search_close_btn: TemplateChild<gtk4::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnOverlays {
        const NAME: &'static str = "RnOverlays";
        type Type = super::RnOverlays;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnOverlays {
        fn constructed(&self) {
            self.parent_constructed();

            self.setup_toolbar_overlay();
        }

        fn dispose(&self) {
            self.dispose_template();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RnOverlays {}
    impl RnOverlays {
        fn setup_toolbar_overlay(&self) {
            self.toolbar_overlay
                .set_measure_overlay(&*self.colorpicker, true);
            self.toolbar_overlay
                .set_measure_overlay(&*self.penpicker, true);
            self.toolbar_overlay
                .set_measure_overlay(&*self.diagram_bar, true);
            self.toolbar_overlay
                .set_measure_overlay(&*self.sidebar_box, true);
            self.toolbar_overlay
                .set_measure_overlay(&*self.search_box, true);
        }
    }
}

/// The default timeout for regular text toasts.
pub(crate) const TEXT_TOAST_TIMEOUT_DEFAULT: Option<Duration> = Some(Duration::from_secs(5));

glib::wrapper! {
    pub(crate) struct RnOverlays(ObjectSubclass<imp::RnOverlays>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnOverlays {
    fn default() -> Self {
        Self::new()
    }
}

impl RnOverlays {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn penpicker(&self) -> RnPenPicker {
        self.imp().penpicker.get()
    }

    pub(crate) fn colorpicker(&self) -> RnColorPicker {
        self.imp().colorpicker.get()
    }

    pub(crate) fn toast_overlay(&self) -> adw::ToastOverlay {
        self.imp().toast_overlay.get()
    }

    pub(crate) fn progressbar(&self) -> ProgressBar {
        self.imp().progressbar.get()
    }

    pub(crate) fn tabview(&self) -> adw::TabView {
        self.imp().tabview.get()
    }

    pub(crate) fn sidebar_box(&self) -> gtk4::Box {
        self.imp().sidebar_box.get()
    }

    pub(crate) fn sidebar_scroller(&self) -> ScrolledWindow {
        self.imp().sidebar_scroller.get()
    }

    pub(crate) fn penssidebar(&self) -> RnPensSideBar {
        self.imp().penssidebar.get()
    }

    pub(crate) fn search_box(&self) -> gtk4::Box {
        self.imp().search_box.get()
    }

    pub(crate) fn search_entry(&self) -> gtk4::SearchEntry {
        self.imp().search_entry.get()
    }

    #[allow(unused)]
    pub(crate) fn search_counter(&self) -> gtk4::Label {
        self.imp().search_counter.get()
    }

    #[allow(unused)]
    pub(crate) fn search_prev_btn(&self) -> gtk4::Button {
        self.imp().search_prev_btn.get()
    }

    #[allow(unused)]
    pub(crate) fn search_next_btn(&self) -> gtk4::Button {
        self.imp().search_next_btn.get()
    }

    #[allow(unused)]
    pub(crate) fn search_close_btn(&self) -> gtk4::Button {
        self.imp().search_close_btn.get()
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        imp.colorpicker.get().init(appwindow);
        imp.penssidebar.get().init(appwindow);
        imp.penpicker.get().init(appwindow);
        imp.penssidebar.get().brush_page().init(appwindow);
        imp.penssidebar.get().shaper_page().init(appwindow);
        imp.penssidebar.get().typewriter_page().init(appwindow);
        imp.penssidebar.get().eraser_page().init(appwindow);
        imp.penssidebar.get().selector_page().init(appwindow);
        imp.penssidebar.get().tools_page().init(appwindow);

        self.setup_colorpicker(appwindow);
        self.setup_diagram_bar(appwindow);
        self.setup_tabview(appwindow);
        self.setup_search(appwindow);
    }

    fn setup_colorpicker(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        imp.colorpicker.connect_notify_local(
            Some("stroke-color"),
            clone!(
                #[weak]
                appwindow,
                move |colorpicker, _paramspec| {
                    let Some(canvas) = appwindow.active_tab_canvas() else {
                        return;
                    };
                    let mut stroke_color = colorpicker.stroke_color().into_compose_color();
                    stroke_color.a = 1.0;
                    let current_pen_style = canvas.engine_ref().current_pen_style_w_override();

                    match current_pen_style {
                        PenStyle::Typewriter => {
                            let widget_flags = canvas.engine_mut().text_change_color(stroke_color);
                            appwindow.handle_widget_flags(widget_flags, &canvas);
                        }
                        PenStyle::Selector => {
                            let widget_flags = canvas
                                .engine_mut()
                                .change_selection_stroke_colors(stroke_color);
                            appwindow.handle_widget_flags(widget_flags, &canvas);
                        }
                        PenStyle::Brush | PenStyle::Shaper | PenStyle::Eraser | PenStyle::Tools => {
                        }
                    }

                    // We have a global colorpicker, so we apply it to all styles
                    appwindow
                        .engine_config()
                        .write()
                        .pens_config
                        .set_all_stroke_colors(stroke_color);
                }
            ),
        );

        imp.colorpicker.connect_notify_local(
            Some("fill-color"),
            clone!(
                #[weak]
                appwindow,
                move |colorpicker, _paramspec| {
                    let Some(canvas) = appwindow.active_tab_canvas() else {
                        return;
                    };
                    let fill_color = colorpicker.fill_color().into_compose_color();
                    let stroke_style = canvas.engine_ref().current_pen_style_w_override();

                    match stroke_style {
                        PenStyle::Selector => {
                            let widget_flags =
                                canvas.engine_mut().change_selection_fill_colors(fill_color);
                            appwindow.handle_widget_flags(widget_flags, &canvas);
                        }
                        PenStyle::Typewriter
                        | PenStyle::Brush
                        | PenStyle::Shaper
                        | PenStyle::Eraser
                        | PenStyle::Tools => {}
                    }

                    // We have a global colorpicker, so we apply it to all styles
                    appwindow
                        .engine_config()
                        .write()
                        .pens_config
                        .set_all_fill_colors(fill_color);
                }
            ),
        );
    }

    fn setup_tabview(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        imp.tabview.connect_selected_page_notify(clone!(
            #[weak]
            appwindow,
            move |_| {
                let Some(active_tab_page) = appwindow.active_tab_page() else {
                    return;
                };
                let active_canvaswrapper = active_tab_page
                    .child()
                    .downcast::<RnCanvasWrapper>()
                    .unwrap();
                appwindow.tabs_set_unselected_inactive();
                let widget_flags = active_canvaswrapper.canvas().engine_mut().set_active(true);
                appwindow.handle_widget_flags(widget_flags, &active_canvaswrapper.canvas());
                appwindow.refresh_ui();
                appwindow.sidebar().pagesnavigator().schedule_refresh();
            }
        ));

        imp.tabview.connect_page_attached(clone!(
            #[weak]
            appwindow,
            move |_, page, _| {
                let canvaswrapper = page.child().downcast::<RnCanvasWrapper>().unwrap();
                canvaswrapper.init_reconnect(&appwindow);
                canvaswrapper.connect_to_tab_page(page);
                let widget_flags = canvaswrapper.canvas().engine_mut().set_active(true);
                appwindow.handle_widget_flags(widget_flags, &canvaswrapper.canvas());
            }
        ));

        imp.tabview.connect_page_detached(clone!(move |_, page, _| {
            let canvaswrapper = page.child().downcast::<RnCanvasWrapper>().unwrap();
            let _ = canvaswrapper.canvas().engine_mut().set_active(false);
            canvaswrapper.disconnect_connections();
        }));

        imp.tabview.connect_close_page(clone!(
            #[weak]
            appwindow,
            #[upgrade_or]
            glib::Propagation::Stop,
            move |_, page| {
                glib::spawn_future_local(clone!(
                    #[weak]
                    appwindow,
                    #[weak]
                    page,
                    async move {
                        let close_finish_confirm = if page
                            .child()
                            .downcast::<RnCanvasWrapper>()
                            .unwrap()
                            .canvas()
                            .unsaved_changes()
                        {
                            dialogs::dialog_close_tab(&appwindow, &page).await
                        } else {
                            true
                        };

                        appwindow.close_tab_finish(&page, close_finish_confirm);
                    }
                ));

                glib::Propagation::Stop
            }
        ));

        imp.tabview.connect_setup_menu(clone!(
            #[weak]
            appwindow,
            move |tabview, page| {
                if let Some(page) = page {
                    let action_active_tab_move_left = appwindow
                        .lookup_action("active-tab-move-left")
                        .unwrap()
                        .downcast::<gio::SimpleAction>()
                        .unwrap();
                    let action_active_tab_move_right = appwindow
                        .lookup_action("active-tab-move-right")
                        .unwrap()
                        .downcast::<gio::SimpleAction>()
                        .unwrap();
                    let action_active_tab_close = appwindow
                        .lookup_action("active-tab-close")
                        .unwrap()
                        .downcast::<gio::SimpleAction>()
                        .unwrap();
                    let action_active_tab_move_window = appwindow
                        .lookup_action("active-tab-move-to-new-window")
                        .unwrap()
                        .downcast::<gio::SimpleAction>()
                        .unwrap();

                    tabview.set_selected_page(page);

                    let n_pages = tabview.n_pages();
                    let pos = tabview.page_position(page);
                    action_active_tab_move_left.set_enabled(pos > 0);
                    action_active_tab_move_right.set_enabled(pos + 1 < n_pages);
                    action_active_tab_close.set_enabled(n_pages > 1);
                    action_active_tab_move_window.set_enabled(n_pages > 1);
                }
            }
        ));

        imp.tabview.connect_create_window(clone!(
            #[weak]
            appwindow,
            #[upgrade_or_default]
            move |_tab| {
                use crate::RnApp;
                if let Some(rn_app_out) = appwindow.application() {
                    let rnapp = rn_app_out.downcast::<RnApp>().unwrap();
                    Some(rnapp.new_appwindow_init_return_tab())
                } else {
                    None
                }
            }
        ));
    }

    pub(crate) fn progressbar_start_pulsing(&self) {
        const PULSE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(300);

        self.imp()
            .progresspulses_active
            .set(self.imp().progresspulses_active.get().saturating_add(1));

        if let Some(src) =
            self.imp()
                .progresspulse_id
                .replace(Some(glib::source::timeout_add_local(
                    PULSE_INTERVAL,
                    clone!(
                        #[weak(rename_to=appwindow)]
                        self,
                        #[upgrade_or]
                        glib::ControlFlow::Break,
                        move || {
                            appwindow.progressbar().pulse();

                            glib::ControlFlow::Continue
                        }
                    ),
                )))
        {
            src.remove();
        }
    }

    pub(crate) fn progressbar_finish(&self) {
        const FINISH_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(300);

        self.progressbar().set_fraction(1.);
        self.imp()
            .progresspulses_active
            .set(self.imp().progresspulses_active.get().saturating_sub(1));

        if self.imp().progresspulses_active.get() == 0 {
            if let Some(src) = self.imp().progresspulse_id.take() {
                src.remove();
            }
            glib::source::timeout_add_local_once(
                FINISH_TIMEOUT,
                clone!(
                    #[weak(rename_to=appwindow)]
                    self,
                    move || {
                        appwindow.progressbar().set_fraction(0.);
                    }
                ),
            );
        }
    }

    #[allow(unused)]
    pub(crate) fn progressbar_abort(&self) {
        self.imp()
            .progresspulses_active
            .set(self.imp().progresspulses_active.get().saturating_sub(1));

        if self.imp().progresspulses_active.get() == 0 {
            if let Some(src) = self.imp().progresspulse_id.take() {
                src.remove();
            }
            self.progressbar().set_fraction(0.);
        }
    }

    pub(crate) fn dispatch_toast_w_button<F: Fn(&adw::Toast) + 'static>(
        &self,
        text: &str,
        button_label: &str,
        button_callback: F,
        timeout: Option<Duration>,
    ) -> glib::WeakRef<adw::Toast> {
        let toast = adw::Toast::builder()
            .title(text)
            .priority(adw::ToastPriority::High)
            .button_label(button_label)
            .timeout(timeout.map(|t| t.as_secs() as u32).unwrap_or(0))
            .build();
        toast.connect_button_clicked(button_callback);
        let toast_ref = glib::WeakRef::new();
        toast_ref.set(Some(&toast));
        self.toast_overlay().add_toast(toast);
        toast_ref
    }

    /// Ensures that only one toast per `singleton_toast` is queued at the same time by dismissing the previous toast.
    ///
    /// `singleton_toast` is a weak reference to a `Toast` which should be held somewhere by the caller.
    /// On subsequent calls the held reference will be replaced by one of the new dispatched toast.
    /// The caller should not modify this weak reference themselves.
    pub(crate) fn dispatch_toast_w_button_singleton<F: Fn(&adw::Toast) + 'static>(
        &self,
        text: &str,
        button_label: &str,
        button_callback: F,
        timeout: Option<Duration>,
        singleton_toast: &glib::WeakRef<adw::Toast>,
    ) {
        if let Some(previous_toast) = singleton_toast.upgrade() {
            previous_toast.dismiss();
        }
        singleton_toast.set(
            self.dispatch_toast_w_button(text, button_label, button_callback, timeout)
                .upgrade()
                .as_ref(),
        );
    }

    pub(crate) fn dispatch_toast_text(&self, text: &str, timeout: Option<Duration>) -> adw::Toast {
        let toast = adw::Toast::builder()
            .title(text)
            .priority(adw::ToastPriority::High)
            .timeout(timeout.map(|t| t.as_secs() as u32).unwrap_or(0))
            .build();
        self.toast_overlay().add_toast(toast.clone());
        toast
    }

    pub(crate) fn dispatch_toast_text_singleton(
        &self,
        text: &str,
        timeout: Option<Duration>,
        singleton_toast: &mut Option<adw::Toast>,
    ) {
        if let Some(previous_toast) = singleton_toast {
            previous_toast.dismiss();
        }
        *singleton_toast = Some(self.dispatch_toast_text(text, timeout));
    }

    pub(crate) fn dispatch_toast_error(&self, err: &str) -> adw::Toast {
        let toast = adw::Toast::builder()
            .title(err)
            .priority(adw::ToastPriority::High)
            .timeout(0)
            .build();
        self.toast_overlay().add_toast(toast.clone());
        error!("{err}");
        toast
    }

    fn setup_search(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        let search_box = imp.search_box.get();
        let search_entry = imp.search_entry.get();
        let search_counter = imp.search_counter.get();
        let search_prev_btn = imp.search_prev_btn.get();
        let search_next_btn = imp.search_next_btn.get();
        let search_close_btn = imp.search_close_btn.get();

        let update_counter = clone!(
            #[weak]
            search_counter,
            move |current: usize, total: usize| {
                if total == 0 {
                    search_counter.set_text(&gettext("No results"));
                } else {
                    search_counter.set_text(&format!("{current} / {total}"));
                }
            }
        );

        // Text changed in search entry
        search_entry.connect_search_changed(clone!(
            #[weak]
            appwindow,
            #[weak]
            search_counter,
            move |entry| {
                let text = entry.text();
                let Some(canvas) = appwindow.active_tab_canvas() else {
                    return;
                };
                if text.trim().is_empty() {
                    canvas.clear_search();
                    search_counter.set_text("");
                } else {
                    let count = canvas.perform_search(text.as_str());
                    if count == 0 {
                        search_counter.set_text(&gettext("No results"));
                    } else {
                        search_counter.set_text(&format!("1 / {count}"));
                    }
                }
            }
        ));

        // Next match
        let trigger_next = clone!(
            #[weak]
            appwindow,
            #[weak]
            search_entry,
            #[strong]
            update_counter,
            move || {
                let Some(canvas) = appwindow.active_tab_canvas() else {
                    return;
                };
                if let Some((cur, total)) = canvas.search_next() {
                    update_counter(cur, total);
                } else {
                    let text = search_entry.text();
                    if !text.trim().is_empty() {
                        let count = canvas.perform_search(text.as_str());
                        update_counter(if count > 0 { 1 } else { 0 }, count);
                    }
                }
            }
        );

        // Previous match
        let trigger_prev = clone!(
            #[weak]
            appwindow,
            #[strong]
            update_counter,
            move || {
                let Some(canvas) = appwindow.active_tab_canvas() else {
                    return;
                };
                if let Some((cur, total)) = canvas.search_prev() {
                    update_counter(cur, total);
                }
            }
        );

        // Close search
        let close_search = clone!(
            #[weak]
            search_box,
            #[weak]
            search_counter,
            #[weak]
            appwindow,
            move || {
                search_box.set_visible(false);
                search_counter.set_text("");
                if let Some(canvas) = appwindow.active_tab_canvas() {
                    canvas.clear_search();
                    canvas.grab_focus();
                }
            }
        );

        search_next_btn.connect_clicked(clone!(
            #[strong]
            trigger_next,
            move |_| {
                trigger_next();
            }
        ));

        search_prev_btn.connect_clicked(clone!(
            #[strong]
            trigger_prev,
            move |_| {
                trigger_prev();
            }
        ));

        search_close_btn.connect_clicked(clone!(
            #[strong]
            close_search,
            move |_| {
                close_search();
            }
        ));

        // Key event controller for Enter, Shift+Enter, and Escape
        let key_controller = gtk4::EventControllerKey::new();
        key_controller.connect_key_pressed(clone!(
            #[strong]
            trigger_next,
            #[strong]
            trigger_prev,
            #[strong]
            close_search,
            move |_, keyval, _, state| {
                if keyval == gtk4::gdk::Key::Escape {
                    close_search();
                    glib::Propagation::Stop
                } else if keyval == gtk4::gdk::Key::Return || keyval == gtk4::gdk::Key::KP_Enter {
                    if state.contains(gtk4::gdk::ModifierType::SHIFT_MASK) {
                        trigger_prev();
                    } else {
                        trigger_next();
                    }
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
        ));
        search_entry.add_controller(key_controller);
    }

    fn diagram_shape_buttons(
        &self,
    ) -> [(gtk4::ToggleButton, ShapeBuilderType); 6] {
        let imp = self.imp();
        [
            (
                imp.diagram_rounded_rect_btn.get(),
                ShapeBuilderType::RoundedRectangle,
            ),
            (imp.diagram_rect_btn.get(), ShapeBuilderType::Rectangle),
            (imp.diagram_diamond_btn.get(), ShapeBuilderType::Diamond),
            (imp.diagram_ellipse_btn.get(), ShapeBuilderType::Ellipse),
            (imp.diagram_arrow_btn.get(), ShapeBuilderType::Arrow),
            (imp.diagram_line_btn.get(), ShapeBuilderType::Line),
        ]
    }

    fn setup_diagram_bar(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        for (toggle, builder_type) in self.diagram_shape_buttons() {
            toggle.connect_toggled(clone!(
                #[weak(rename_to = overlays)]
                self,
                #[weak]
                appwindow,
                move |btn| {
                    if overlays.imp().diagram_bar_updating.get() {
                        return;
                    }
                    if !btn.is_active() {
                        overlays.refresh_diagram_bar(&appwindow);
                        return;
                    }
                    appwindow
                        .engine_config()
                        .write()
                        .pens_config
                        .shaper_config
                        .builder_type = builder_type;
                    if let Some(canvas) = appwindow.active_tab_canvas() {
                        let mut wf = canvas.engine_mut().change_pen_style(PenStyle::Shaper);
                        wf.refresh_ui = true;
                        appwindow.handle_widget_flags(wf, &canvas);
                    } else {
                        overlays.refresh_diagram_bar(&appwindow);
                    }
                }
            ));
        }

        imp.diagram_rough_toggle.connect_toggled(clone!(
            #[weak(rename_to = overlays)]
            self,
            #[weak]
            appwindow,
            move |btn| {
                if overlays.imp().diagram_bar_updating.get() {
                    return;
                }
                let style = if btn.is_active() {
                    ShaperStyle::Rough
                } else {
                    ShaperStyle::Smooth
                };
                appwindow
                    .engine_config()
                    .write()
                    .pens_config
                    .shaper_config
                    .style = style;
                if let Some(canvas) = appwindow.active_tab_canvas() {
                    let mut wf = canvas.engine_mut().change_pen_style(PenStyle::Shaper);
                    wf.refresh_ui = true;
                    appwindow.handle_widget_flags(wf, &canvas);
                } else {
                    overlays.refresh_diagram_bar(&appwindow);
                }
            }
        ));
    }

    pub(crate) fn refresh_diagram_bar(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        let is_shaper = appwindow
            .active_tab_canvas()
            .is_some_and(|c| c.engine_ref().current_pen_style_w_override() == PenStyle::Shaper);
        let show = is_shaper || imp.diagram_bar_pinned.get();
        imp.diagram_bar.set_visible(show);

        let shaper_config = appwindow
            .engine_config()
            .read()
            .pens_config
            .shaper_config
            .clone();

        imp.diagram_bar_updating.set(true);
        let active_icon = shaper_config.builder_type.to_icon_name();
        for (btn, builder_type) in self.diagram_shape_buttons() {
            btn.set_active(is_shaper && builder_type.to_icon_name() == active_icon);
        }
        imp.diagram_rough_toggle
            .set_active(matches!(shaper_config.style, ShaperStyle::Rough));
        imp.diagram_bar_updating.set(false);
    }

    pub(crate) fn toggle_diagram_bar_pinned(&self, appwindow: &RnAppWindow) -> bool {
        let pinned = !self.imp().diagram_bar_pinned.get();
        self.imp().diagram_bar_pinned.set(pinned);
        self.refresh_diagram_bar(appwindow);
        pinned
    }
}
