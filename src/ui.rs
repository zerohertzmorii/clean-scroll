//! Event-driven native settings window; no GUI runtime or idle animation.
use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use crate::app_events::Event;
use crate::{wide, small_icon_size, SmallIcon, AUTOSTART, FINE, PROFILE_CLASSIC, PROFILE_FLUID, QUIT, TOGGLE};
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemServices::{SS_CENTERIMAGE, SS_NOPREFIX};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Accessibility::{HIGHCONTRASTW, HCF_HIGHCONTRASTON};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus, IsWindowEnabled};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::Win32::UI::Shell::{SetWindowSubclass, RemoveWindowSubclass, DefSubclassProc};

pub const UI_COMMAND: u32 = WM_APP + 2;
pub const UI_REFRESH: u32 = WM_APP + 3;
pub const UI_VALUE: u32 = WM_APP + 4;
pub const SLIDER_SPEED: u32 = 210;
pub const SLIDER_SMOOTH: u32 = 211;
const CLASS_NAME: &str = "CleanScrollSettings01";
const TBM_GETPOS: u32 = WM_USER;
const WIDTH: i32 = 432;
const HEIGHT: i32 = 560;
const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
const EX_STYLE: u32 = WS_EX_CONTROLPARENT;

#[derive(Clone, Copy)]
struct Area(i32,i32,i32,i32);
impl Area {
    fn rect(self, d:u32)->RECT {
        RECT{left:px(self.0,d),top:px(self.1,d),right:px(self.0+self.2,d),bottom:px(self.1+self.3,d)}
    }
}
const LABEL_SPEED:u32=212;
const LABEL_SMOOTH:u32=213;
// Native, non-tabbable labels must immediately precede their trackbars in Z order.
const LAYOUT: [(u32,Area);10] = [
    (TOGGLE,Area(246,86,146,36)),
    (PROFILE_CLASSIC,Area(24,164,188,34)),
    (PROFILE_FLUID,Area(220,164,188,34)),
    (LABEL_SPEED,Area(24,209,220,22)),
    (SLIDER_SPEED,Area(24,232,384,30)),
    (LABEL_SMOOTH,Area(24,269,220,22)),
    (SLIDER_SMOOTH,Area(24,292,384,30)),
    (FINE,Area(24,428,384,39)),
    (AUTOSTART,Area(24,472,384,39)),
    (QUIT,Area(334,522,74,30)),
];
const SPEED_VALUE:Area=Area(294,209,114,22);
const SMOOTH_VALUE:Area=Area(294,269,114,22);
const TAIL:Area=Area(24,323,384,22);
const PREVIEW:Area=Area(24,349,384,65);
fn px(v:i32,d:u32)->i32 { ((i64::from(v)*i64::from(d)+48)/96) as i32 }
fn fitted_dpi(dpi:u32,w:i32,h:i32)->u32 {
    let fit=(i64::from(w.max(0))*96/i64::from(WIDTH)).min(i64::from(h.max(0))*96/i64::from(HEIGHT));
    dpi.max(72).min(fit.clamp(72,i64::from(u32::MAX)) as u32)
}
const fn rgb(r:u32,g:u32,b:u32)->u32 { r|(g<<8)|(b<<16) }

#[derive(Clone,Copy)]
struct Palette {
    bg:u32,surface:u32,raised:u32,border:u32,text:u32,muted:u32,
    accent:u32,on_accent:u32,selected:u32,pressed:u32,disabled:u32,hc:bool,
}
impl Palette {
    fn dark()->Self {
        Self{bg:rgb(24,29,32),surface:rgb(32,39,42),raised:rgb(41,49,53),
            border:rgb(76,88,92),text:rgb(241,246,242),muted:rgb(177,190,190),
            accent:rgb(111,221,181),on_accent:rgb(14,39,31),selected:rgb(36,65,56),
            pressed:rgb(56,76,72),disabled:rgb(143,157,157),hc:false}
    }
    unsafe fn system()->Self {
        let mut hc:HIGHCONTRASTW=std::mem::zeroed();
        hc.cbSize=std::mem::size_of::<HIGHCONTRASTW>() as u32;
        if SystemParametersInfoW(SPI_GETHIGHCONTRAST,hc.cbSize,(&mut hc as *mut HIGHCONTRASTW).cast(),0)!=0
            && hc.dwFlags&HCF_HIGHCONTRASTON!=0 {
            let bg=GetSysColor(COLOR_WINDOW);let text=GetSysColor(COLOR_WINDOWTEXT);
            let accent=GetSysColor(COLOR_HIGHLIGHT);
            Self{bg,surface:bg,raised:bg,border:text,text,muted:text,accent,
                on_accent:GetSysColor(COLOR_HIGHLIGHTTEXT),selected:accent,pressed:accent,
                disabled:GetSysColor(COLOR_GRAYTEXT),hc:true}
        }else{Self::dark()}
    }
}
struct Fonts {body:HFONT,small:HFONT,strong:HFONT,title:HFONT,icon:HICON}
impl Fonts {
    unsafe fn new(d:u32)->Self {
        unsafe fn font(s:i32,w:i32,d:u32)->HFONT {
            CreateFontW(-px(s,d),0,0,0,w,0,0,0,1,0,0,5,0,wide("Segoe UI").as_ptr())
        }
        Self{body:font(14,400,d),small:font(12,400,d),strong:font(14,600,d),
            title:font(23,600,d),icon:LoadImageW(GetModuleHandleW(null()),1usize as _,IMAGE_ICON,px(46,d),px(46,d),0) as HICON}
    }
}
impl Drop for Fonts {
    fn drop(&mut self){unsafe{
        for f in [self.body,self.small,self.strong,self.title]{if !f.is_null(){DeleteObject(f as _);}}
        if !self.icon.is_null(){DestroyIcon(self.icon);}
    }}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Auto{Off,On,Repair,Unavailable}
impl Auto{
    fn from_flags(w:usize)->Self{
        if w&8!=0{Self::Unavailable}else if w&32!=0{Self::Repair}else if w&4!=0{Self::On}else{Self::Off}
    }
    fn label(self)->&'static str{match self{
        Self::Off=>"Start at sign-in: off",Self::On=>"Start at sign-in: on",
        Self::Repair=>"Repair old autostart",Self::Unavailable=>"Autostart unavailable"
    }}
}
// Monitor, work area and actual DPI, not the fitted layout DPI.
type LayoutKey=(isize,i32,i32,i32,i32,u32);
// Strong references protect state and selected drawing objects through reentry.
struct View{
    owner:HWND,speed:Cell<u32>,smoothing:Cell<u32>,fluid:Cell<bool>,active:Cell<bool>,
    fine:Cell<bool>,auto:Cell<Auto>,dpi:Cell<u32>,palette:Cell<Palette>,fonts:RefCell<Rc<Fonts>>,
    layout_key:Cell<Option<LayoutKey>>,layout_busy:Cell<bool>,layout_ready:Cell<bool>,moving:Cell<bool>,
    caption_icon:RefCell<SmallIcon>,caption_size:Cell<(i32,i32)>,
}
impl View{
    fn fonts(&self)->Rc<Fonts>{self.fonts.borrow().clone()}
    unsafe fn set_dpi(&self,d:u32){
        if self.dpi.get()!=d{
            let next=Rc::new(Fonts::new(d));
            self.dpi.set(d);
            let old=self.fonts.replace(next);drop(old);
        }
    }
}
thread_local!{
    static PENDING_VIEW:RefCell<Option<Rc<View>>>=const{RefCell::new(None)};
    static LIVE_VIEW:RefCell<Option<(HWND,Rc<View>)>>=const{RefCell::new(None)};
}
pub fn settings_window()->HWND{
    LIVE_VIEW.with(|s|s.borrow().as_ref().map_or(null_mut(),|(w,_)|*w))
}
fn view_for(hwnd:HWND)->Option<Rc<View>>{
    LIVE_VIEW.with(|s|s.borrow().as_ref().filter(|(w,_)|*w==hwnd).map(|(_,v)|v.clone()))
}
fn remove_view(hwnd:HWND){
    let old=LIVE_VIEW.with(|s|{let mut s=s.borrow_mut();if s.as_ref().is_some_and(|(w,_)|*w==hwnd){s.take()}else{None}});
    drop(old);
}
unsafe fn create_control(hwnd:HWND,view:&View,id:u32,a:Area)->bool{
    let (class,name,style)=match id{
        TOGGLE=>("BUTTON","Enable smoothing",BS_OWNERDRAW as u32),
        PROFILE_CLASSIC=>("BUTTON","Classic (selected)",BS_OWNERDRAW as u32),
        PROFILE_FLUID=>("BUTTON","Fluid (experimental)",BS_OWNERDRAW as u32),
        FINE=>("BUTTON","Fine wheel steps: on",BS_OWNERDRAW as u32),
        AUTOSTART=>("BUTTON","Start at sign-in: off",BS_OWNERDRAW as u32),
        QUIT=>("BUTTON","Exit",BS_OWNERDRAW as u32),
        LABEL_SPEED=>("STATIC","Speed",SS_CENTERIMAGE|SS_NOPREFIX),
        LABEL_SMOOTH=>("STATIC","Smoothing",SS_CENTERIMAGE|SS_NOPREFIX),
        SLIDER_SPEED=>("msctls_trackbar32","",TBS_NOTICKS as u32),
        SLIDER_SMOOTH=>("msctls_trackbar32","",TBS_NOTICKS as u32),
        _=>return false,
    };
    let r=a.rect(view.dpi.get());
    let is_label=matches!(id,LABEL_SPEED|LABEL_SMOOTH);
    let control=CreateWindowExW(0,wide(class).as_ptr(),wide(name).as_ptr(),
        WS_CHILD|WS_VISIBLE|style|(if is_label{0}else{WS_TABSTOP}),r.left,r.top,r.right-r.left,r.bottom-r.top,
        hwnd,id as usize as _,GetModuleHandleW(null()),null());
    if control.is_null(){return false;}
    // WM_PRINTCLIENT is a handle-only drawing request. Render these custom
    // controls directly, without depending on pointer-bearing cross-thread
    // WM_DRAWITEM / WM_NOTIFY messages from a PrintWindow request.
    if !is_label && SetWindowSubclass(control,Some(print_control),id as usize,0)==0{return false;}
    // Explicit order instead of relying on the insertion behavior of CreateWindowExW.
    if SetWindowPos(control,HWND_BOTTOM,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE)==0{return false;}
    if is_label{SendMessageW(control,WM_SETFONT,view.fonts().strong as usize,1);}
    if matches!(id,SLIDER_SPEED|SLIDER_SMOOTH){
        let (min,max,value)=if id==SLIDER_SPEED{(50,200,100)}else{(40,400,160)};
        SendMessageW(control,TBM_SETRANGEMIN,0,min);
        SendMessageW(control,TBM_SETRANGEMAX,0,max);
        SendMessageW(control,TBM_SETPOS,1,value);
    }
    true
}
struct LayoutGuard<'a>(&'a Cell<bool>);
impl Drop for LayoutGuard<'_>{fn drop(&mut self){self.0.set(false);}}
unsafe fn update_caption_icon(hwnd:HWND,view:&View,actual:u32){
    let size=small_icon_size(actual);
    if view.caption_size.get()==size{return;}
    let next=SmallIcon::load(1,size);
    if next.handle.is_null(){return;}
    let handle=next.handle;
    let old=view.caption_icon.replace(next);
    view.caption_size.set(size);
    SendMessageW(hwnd,WM_SETICON,ICON_SMALL as usize,handle as isize);
    // The old icon remains alive until the synchronous replacement completes.
    drop(old);
}
unsafe fn relayout(hwnd:HWND,view:&View,suggested:Option<RECT>,actual:u32,force:bool){
    if !view.layout_ready.get()||view.layout_busy.replace(true){return;}
    let _guard=LayoutGuard(&view.layout_busy);
    if IsIconic(hwnd)!=0{return;}
    let actual=actual.max(96);
    let monitor=match suggested.as_ref(){Some(r)=>MonitorFromRect(r,MONITOR_DEFAULTTONEAREST),
        None=>MonitorFromWindow(hwnd,MONITOR_DEFAULTTONEAREST)};
    let mut mi:MONITORINFO=std::mem::zeroed();
    mi.cbSize=std::mem::size_of::<MONITORINFO>() as u32;
    let work=(GetMonitorInfoW(monitor,&mut mi)!=0).then_some(mi.rcWork);
    let key=work.map(|r|(monitor as isize,r.left,r.top,r.right,r.bottom,actual));
    if !force&&key==view.layout_key.get(){return;}
    view.layout_key.set(key);
    let mut frame=RECT::default();
    if AdjustWindowRectExForDpi(&mut frame,STYLE,0,EX_STYLE,actual)==0{AdjustWindowRectEx(&mut frame,STYLE,0,EX_STYLE);}
    let fw=frame.right-frame.left;let fh=frame.bottom-frame.top;
    let d=work.map_or(actual,|r|fitted_dpi(actual,r.right-r.left-fw,r.bottom-r.top-fh));
    // Native static controls retain their assigned HFONT. Keep the previous
    // resources alive until all labels have switched to the new font.
    let old_fonts=view.fonts();
    let changed=view.dpi.get()!=d;
    view.set_dpi(d);
    let new_fonts=view.fonts();
    let w=px(WIDTH,d)+fw;let h=px(HEIGHT,d)+fh;
    let mut old=RECT::default();GetWindowRect(hwnd,&mut old);
    let origin=suggested.unwrap_or(old);
    // During a native move loop honor the suggested DPI position. Fit and
    // clamp against the final work area when the move finishes.
    let (x,y)=if view.moving.get(){(origin.left,origin.top)}else{work.map_or((origin.left,origin.top),|r|(
        origin.left.clamp(r.left,(r.right-w).max(r.left)),
        origin.top.clamp(r.top,(r.bottom-h).max(r.top))))};
    if x!=old.left||y!=old.top||w!=old.right-old.left||h!=old.bottom-old.top{
        if SetWindowPos(hwnd,null_mut(),x,y,w,h,SWP_NOZORDER|SWP_NOACTIVATE)==0{view.layout_key.set(None);}
    }
    for (id,a) in LAYOUT{
        let child=GetDlgItem(hwnd,id as i32);
        if !child.is_null(){let r=a.rect(d);
            if changed&&matches!(id,LABEL_SPEED|LABEL_SMOOTH){SendMessageW(child,WM_SETFONT,new_fonts.strong as usize,1);}
            SetWindowPos(child,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);
            InvalidateRect(child,null(),0);
        }
    }
    update_caption_icon(hwnd,view,actual);
    InvalidateRect(hwnd,null(),0);
    drop(old_fonts);
}
unsafe fn fill(h:HDC,r:RECT,c:u32){SetDCBrushColor(h,c);FillRect(h,&r,GetStockObject(DC_BRUSH) as _);}
unsafe fn shape(h:HDC,r:RECT,rad:i32,bg:u32,edge:u32){
    let b=SelectObject(h,GetStockObject(DC_BRUSH));let p=SelectObject(h,GetStockObject(DC_PEN));
    SetDCBrushColor(h,bg);SetDCPenColor(h,edge);
    RoundRect(h,r.left,r.top,r.right,r.bottom,rad,rad);
    SelectObject(h,p);SelectObject(h,b);
}
unsafe fn circle(h:HDC,r:RECT,bg:u32,edge:u32){
    let b=SelectObject(h,GetStockObject(DC_BRUSH));let p=SelectObject(h,GetStockObject(DC_PEN));
    SetDCBrushColor(h,bg);SetDCPenColor(h,edge);Ellipse(h,r.left,r.top,r.right,r.bottom);
    SelectObject(h,p);SelectObject(h,b);
}
unsafe fn label(h:HDC,mut r:RECT,s:&str,f:HFONT,c:u32,align:u32){
    let mut buf=[0u16;160];let mut n=0;
    for u in s.encode_utf16().take(159){buf[n]=u;n+=1;}
    let old=SelectObject(h,if f.is_null(){GetStockObject(DEFAULT_GUI_FONT)}else{f as _});
    SetBkMode(h,TRANSPARENT as i32);SetTextColor(h,c);
    DrawTextW(h,buf.as_ptr(),n as i32,&mut r,align|DT_VCENTER|DT_SINGLELINE|DT_NOPREFIX|DT_END_ELLIPSIS);
    SelectObject(h,old);
}
fn tail_duration(fluid:bool,smoothing:u32)->u32{smoothing*if fluid{1}else{3}}

// Model preview follows slider values and selected profile. Drawing is only
// performed during existing paint events, never by a recurring timer.
unsafe fn draw_preview(h:HDC,v:&View,p:Palette,f:&Fonts){
    let d=v.dpi.get();
    let a=|x,y,w,z|Area(x,y,w,z).rect(d);
    let model=crate::curve_preview::build(v.fluid.get(),v.speed.get(),v.smoothing.get(),12);
    label(h,a(24,349,384,18),&format!("One-notch model: {} units; last output {} ms",model.total,model.last_ms),f.small,p.muted,DT_LEFT);
    let graph=a(24,372,384,42);
    fill(h,graph,p.surface);
    let width=(graph.right-graph.left-2).max(1);
    let height=(graph.bottom-graph.top-2).max(1);
    let duration=tail_duration(v.fluid.get(),v.smoothing.get()).max(12);
    // Stair-step cumulative nominal output on a fixed time scale for this
    // profile. DC_PEN is stock; restore the previous pen and color.
    let old=SelectObject(h,GetStockObject(DC_PEN));
    let old_color=SetDCPenColor(h,if p.hc{p.text}else{p.accent});
    let left=graph.left+1;let bottom=graph.bottom-1;
    MoveToEx(h,left,bottom,null_mut());
    let mut y=bottom;
    for (i,total) in model.samples[..model.frames].iter().enumerate(){
        let t=((i as u32+1)*12).min(duration);
        let x=left+(i64::from(width)*i64::from(t)/i64::from(duration)) as i32;
        let next=bottom-height*(*total)/model.total.max(1);
        LineTo(h,x,y);LineTo(h,x,next);y=next;
    }
    LineTo(h,left+width,y);
    SetDCPenColor(h,old_color);SelectObject(h,old);
}

unsafe fn scene(hwnd:HWND,h:HDC,v:&View){
    let d=v.dpi.get();let p=v.palette.get();let f=v.fonts();
    let a=|x,y,w,z|Area(x,y,w,z).rect(d);
    let mut r=RECT::default();GetClientRect(hwnd,&mut r);fill(h,r,p.bg);
    if !f.icon.is_null(){DrawIconEx(h,px(22,d),px(13,d),f.icon,px(46,d),px(46,d),0,null_mut(),DI_NORMAL);}
    label(h,a(78,13,328,29),"Clean Scroll",f.title,p.text,DT_LEFT);
    label(h,a(79,43,328,19),"Mouse wheel smoothing",f.body,p.muted,DT_LEFT);
    shape(h,a(20,76,392,56),px(12,d),p.surface,p.border);
    let active=v.active.get();
    circle(h,a(32,91,9,9),if active{p.accent}else{p.muted},p.surface);
    label(h,a(49,83,187,23),if active{"Smoothing on"}else{"Smoothing off"},f.strong,p.text,DT_LEFT);
    label(h,a(32,106,206,17),if active{"Enabled locally"}else{"Standard wheel input"},f.small,p.muted,DT_LEFT);
    label(h,a(24,139,220,22),"Scroll profile",f.strong,p.text,DT_LEFT);
    if active{label(h,a(223,139,185,22),"Turn off to switch",f.small,p.muted,DT_RIGHT);}
    label(h,SPEED_VALUE.rect(d),&format!("{}%",v.speed.get()),f.strong,if p.hc{p.text}else{p.accent},DT_RIGHT);
    label(h,SMOOTH_VALUE.rect(d),&format!("{} ms",v.smoothing.get()),f.strong,if p.hc{p.text}else{p.accent},DT_RIGHT);
    label(h,TAIL.rect(d),&format!("{} tail: up to {} ms",if v.fluid.get(){"Fluid"}else{"Classic"},tail_duration(v.fluid.get(),v.smoothing.get())),f.small,p.muted,DT_LEFT);
    draw_preview(h,v,p,&f);
    fill(h,a(24,422,384,1),p.border);fill(h,a(24,516,384,1),p.border);
    label(h,a(24,523,302,28),"Close window to keep running in tray.",f.small,p.muted,DT_LEFT);
}
unsafe fn paint(hwnd:HWND,v:&View){
    let mut ps=PAINTSTRUCT::default();let h=BeginPaint(hwnd,&mut ps);
    if h.is_null(){return;}
    let r=ps.rcPaint;let (w,z)=(r.right-r.left,r.bottom-r.top);
    // Temporary dirty-region buffer only; stock pens/brushes, no persistent bitmap.
    if w>0&&z>0{
        let mem=CreateCompatibleDC(h);
        let bitmap=if mem.is_null(){null_mut()}else{CreateCompatibleBitmap(h,w,z)};
        if !bitmap.is_null(){
            let old=SelectObject(mem,bitmap as _);
            SetViewportOrgEx(mem,-r.left,-r.top,null_mut());
            scene(hwnd,mem,v);
            BitBlt(h,r.left,r.top,w,z,mem,r.left,r.top,SRCCOPY);
            SelectObject(mem,old);DeleteObject(bitmap as _);
        }else{scene(hwnd,h,v);}
        if !mem.is_null(){DeleteDC(mem);}
    }
    EndPaint(hwnd,&ps);
}
unsafe fn draw_slider_to(h:HDC,control:HWND,v:&View){
    let p=v.palette.get();let d=v.dpi.get();
    let mut bounds=RECT::default();GetClientRect(control,&mut bounds);fill(h,bounds,p.bg);
    // Match native thumb/channel geometry; don't invent a separate hit target.
    let mut channel=RECT::default();let mut thumb=RECT::default();
    SendMessageW(control,TBM_GETCHANNELRECT,0,(&mut channel as *mut RECT) as isize);
    SendMessageW(control,TBM_GETTHUMBRECT,0,(&mut thumb as *mut RECT) as isize);
    let x=(thumb.left+thumb.right)/2;let y=(thumb.top+thumb.bottom)/2;
    let left=channel.left.min(x);let right=channel.right.max(x);
    let half=px(2,d).max(1);
    shape(h,RECT{left,top:y-half,right,bottom:y+half},px(4,d),p.border,p.border);
    if x>left{shape(h,RECT{left,top:y-half,right:x,bottom:y+half},px(4,d),p.accent,p.accent);}
    let rad=px(7,d).max(3);
    circle(h,RECT{left:x-rad,top:y-rad,right:x+rad+1,bottom:y+rad+1},p.text,p.accent);
    if GetFocus()==control{let mut r=bounds;InflateRect(&mut r,-1,-1);DrawFocusRect(h,&r);}
}
unsafe fn draw_button_to(h:HDC,r:RECT,id:u32,state:u32,v:&View){
    let p=v.palette.get();let d=v.dpi.get();let f=v.fonts();
    let disabled=state&ODS_DISABLED!=0;let pressed=state&ODS_SELECTED!=0;
    let selected=match id{PROFILE_CLASSIC=>!v.fluid.get(),PROFILE_FLUID=>v.fluid.get(),_=>false};
    fill(h,r,if id==TOGGLE{p.surface}else{p.bg});
    if matches!(id,FINE|AUTOSTART){
        let auto=v.auto.get();let on=if id==FINE{v.fine.get()}else{auto==Auto::On};
        let state=if id==AUTOSTART&&auto==Auto::Repair{"Repair"}
            else if id==AUTOSTART&&auto==Auto::Unavailable{"Unavailable"}else if on{"On"}else{"Off"};
        let row_bg=if pressed&&!disabled{p.pressed}else{p.bg};
        if pressed&&!disabled{shape(h,r,px(8,d),row_bg,p.border);}
        let fg=if disabled{p.disabled}else if pressed&&p.hc{p.on_accent}else{p.text};
        let muted=if pressed&&p.hc{p.on_accent}else{p.muted};
        let left=r.left+px(4,d);let end=r.right-px(113,d);
        label(h,RECT{left,top:r.top,right:end,bottom:r.top+px(21,d)},
            if id==FINE{"Fine wheel steps"}else{"Start at sign-in"},f.strong,fg,DT_LEFT);
        label(h,RECT{left,top:r.top+px(20,d),right:end,bottom:r.bottom},
            if id==FINE{"Pass small steps through unchanged"}else if auto==Auto::Repair{"Old installation is missing"}
            else if auto==Auto::Unavailable{"Check the autostart entry"}else{"Launch with Windows"},f.small,muted,DT_LEFT);
        let s=RECT{left:r.right-px(101,d),top:r.top+px(7,d),right:r.right-px(3,d),bottom:r.bottom-px(7,d)};
        shape(h,s,px(10,d),if on{p.selected}else{p.raised},if on{p.accent}else{p.border});
        label(h,s,state,f.strong,if disabled{p.disabled}else if on&&p.hc{p.on_accent}else if on{p.accent}else{p.text},DT_CENTER);
    }else{
        let primary=id==TOGGLE&&!v.active.get();
        let mut bg=if primary{p.accent}else if selected{p.selected}else{p.raised};
        let mut fg=if primary||(selected&&p.hc){p.on_accent}else{p.text};
        if pressed&&!disabled{bg=if p.hc{p.accent}else if primary{rgb(87,190,151)}else{p.pressed};fg=if p.hc||primary{p.on_accent}else{p.text};}
        if disabled&&!selected{fg=p.disabled;}
        shape(h,r,px(10,d),bg,if primary||selected{p.accent}else{p.border});
        let s=match id{
            TOGGLE=>if v.active.get(){"Disable smoothing"}else{"Enable smoothing"},
            PROFILE_CLASSIC=>if selected{"✓ Classic"}else{"Classic"},
            PROFILE_FLUID=>if selected{"✓ Fluid · experimental"}else{"Fluid · experimental"},
            QUIT=>"Exit",_=>"",
        };
        let mut inner=r;InflateRect(&mut inner,-px(5,d),0);
        label(h,inner,s,f.strong,fg,DT_CENTER);
    }
    if state&ODS_FOCUS!=0{
        let mut focus=r;InflateRect(&mut focus,-px(3,d).max(1),-px(3,d).max(1));DrawFocusRect(h,&focus);
    }
}
// The standard controls have no non-client decoration. Handle explicit
// printing with the existing painting functions and leave all other native
// messages, including accessibility, keyboard and mouse handling, untouched.
unsafe extern "system" fn print_control(control:HWND,msg:u32,wp:WPARAM,lp:LPARAM,id:usize,_data:usize)->LRESULT{
    if msg==WM_NCDESTROY{
        RemoveWindowSubclass(control,Some(print_control),id);
        return DefSubclassProc(control,msg,wp,lp);
    }
    if msg==WM_PRINT || msg==WM_PRINTCLIENT{
        if msg==WM_PRINT && lp&PRF_CLIENT as isize==0{return DefSubclassProc(control,msg,wp,lp);}
        if lp&PRF_CHECKVISIBLE as isize!=0 && IsWindowVisible(control)==0{return 0;}
        let owner=GetParent(control);
        if GetDlgItem(owner,id as i32)==control{
            if let Some(v)=view_for(owner){
                let h=wp as HDC;
                // SaveDC also rejects invalid DC handles. Never dereference
                // message-supplied pointers or change the caller's DC state.
                let saved=SaveDC(h);
                if saved==0{return 0;}
                if matches!(id as u32,SLIDER_SPEED|SLIDER_SMOOTH){
                    draw_slider_to(h,control,&v);
                }else if matches!(id as u32,TOGGLE|FINE|AUTOSTART|PROFILE_CLASSIC|PROFILE_FLUID|QUIT){
                    let mut r=RECT::default();
                    GetClientRect(control,&mut r);
                    let mut state=0;
                    if IsWindowEnabled(control)==0{state|=ODS_DISABLED;}
                    if GetFocus()==control{state|=ODS_FOCUS;}
                    if SendMessageW(control,BM_GETSTATE,0,0)&BST_PUSHED as isize!=0{state|=ODS_SELECTED;}
                    draw_button_to(h,r,id as u32,state,&v);
                }
                RestoreDC(h,saved);
                return 0;
            }
        }
    }
    DefSubclassProc(control,msg,wp,lp)
}
unsafe fn invalidate(hwnd:HWND,v:&View,a:Area){InvalidateRect(hwnd,&a.rect(v.dpi.get()),0);}
unsafe fn refresh_frame(hwnd:HWND,v:&View){
    let p=Palette::system();v.palette.set(p);let dark=i32::from(!p.hc);
    DwmSetWindowAttribute(hwnd,DWMWA_USE_IMMERSIVE_DARK_MODE as u32,(&dark as *const i32).cast(),std::mem::size_of::<i32>() as u32);
    InvalidateRect(hwnd,null(),0);
    for (id,_) in LAYOUT{let c=GetDlgItem(hwnd,id as i32);if !c.is_null(){InvalidateRect(c,null(),0);}}
}

// Some native automation proxies set TBM_SETPOS and notify the parent with
// SB_THUMBPOSITION and lParam=0. Only re-read our own controls; do not trust
// the position packed in wParam or use an unrecognized HWND.
fn slider_source_matches(code:usize,source:usize,control:usize)->bool{
    control!=0&&(source==control||(source==0&&code==SB_THUMBPOSITION as usize))
}
unsafe extern "system" fn proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
    if pointer_message(msg)&&InSendMessageEx(null())!=0{return 0;}
    if msg==WM_NCCREATE{
        if !settings_window().is_null(){return 0;}
        let Some(v)=PENDING_VIEW.with(|s|s.borrow_mut().take())else{return 0;};
        LIVE_VIEW.with(|s|*s.borrow_mut()=Some((hwnd,v)));
        return DefWindowProcW(hwnd,msg,wp,lp);
    }
    let view=view_for(hwnd);
    match msg{
        WM_CREATE=>{
            let Some(v)=view.as_ref()else{return -1;};
            v.set_dpi(GetDpiForWindow(hwnd).max(96));
            for (id,a) in LAYOUT{if !create_control(hwnd,v,id,a){return -1;}}return 0;
        }
        WM_PAINT=>{if let Some(v)=view.as_ref(){paint(hwnd,v);return 0;}}
        WM_PRINTCLIENT=>{
            if let Some(v)=view.as_ref(){
                let h=wp as HDC;
                let saved=SaveDC(h);
                if saved!=0{scene(hwnd,h,v);RestoreDC(h,saved);}
            }
            return 0;
        }
        WM_ERASEBKGND=>return 1,
        WM_CTLCOLORSTATIC if lp!=0=>{
            if let Some(v)=view.as_ref(){
                let c=lp as HWND;
                if [LABEL_SPEED,LABEL_SMOOTH].iter().any(|id|c==GetDlgItem(hwnd,*id as i32)){
                    let h=wp as HDC;let p=v.palette.get();
                    SetTextColor(h,p.text);SetBkColor(h,p.bg);SetDCBrushColor(h,p.bg);
                    return GetStockObject(DC_BRUSH) as isize;
                }
            }
        }
        WM_DRAWITEM if lp!=0=>{
            if let Some(v)=view.as_ref(){
                let item=&*(lp as *const DRAWITEMSTRUCT);
                if LAYOUT.iter().any(|(id,_)|*id==item.CtlID)&&item.hwndItem==GetDlgItem(hwnd,item.CtlID as i32){
                    draw_button_to(item.hDC,item.rcItem,item.CtlID,item.itemState,v);return 1;
                }
            }
        }
        WM_NOTIFY if lp!=0=>{
            let header=&*(lp as *const NMHDR);let id=header.idFrom as u32;
            if header.code==(-12i32 as u32)&&matches!(id,SLIDER_SPEED|SLIDER_SMOOTH)&&header.hwndFrom==GetDlgItem(hwnd,id as i32){
                if let Some(v)=view.as_ref(){let draw=&*(lp as *const NMCUSTOMDRAW);
                    if draw.dwDrawStage==1{draw_slider_to(draw.hdc,header.hwndFrom,v);return 4;}
                }
            }
        }
        WM_HSCROLL=>{
            let Some(v)=view.as_ref()else{return 0;};
            for id in [SLIDER_SPEED,SLIDER_SMOOTH]{
                let control=GetDlgItem(hwnd,id as i32);
                if slider_source_matches(wp&0xffff,lp as usize,control as usize){
                    let raw=SendMessageW(control,TBM_GETPOS,0,0);
                    let value=(if id==SLIDER_SPEED{raw.clamp(50,200)}else{raw.clamp(40,400)}) as u32;
                    if raw!=value as isize{SendMessageW(control,TBM_SETPOS,1,value as isize);}
                    let field=if id==SLIDER_SPEED{&v.speed}else{&v.smoothing};
                    if value!=field.get(){
                        if crate::queue_event(v.owner,Event::Value(id,value)){
                            field.set(value);invalidate(hwnd,v,if id==SLIDER_SPEED{SPEED_VALUE}else{SMOOTH_VALUE});
                            if id==SLIDER_SMOOTH{invalidate(hwnd,v,TAIL);}
                            invalidate(hwnd,v,PREVIEW);
                        }else{SendMessageW(control,TBM_SETPOS,1,field.get() as isize);}
                    }
                    InvalidateRect(control,null(),0);
                    if lp!=0{break;}
                }
            }return 0;
        }
        WM_COMMAND=>{
            let id=(wp&0xffff) as u32;
            if let Some(v)=view.as_ref(){
                if matches!(id,TOGGLE|FINE|AUTOSTART|PROFILE_CLASSIC|PROFILE_FLUID|QUIT)
                    && lp!=0 && lp as HWND==GetDlgItem(hwnd,id as i32) && wp>>16==0{
                    crate::queue_event(v.owner,Event::Command(id));
                }
            }return 0;
        }
        UI_REFRESH=>{
            let Some(v)=view.as_ref()else{return 0;};
            let active=wp&1!=0;let fine=wp&2!=0;let fluid=wp&16!=0;let auto=Auto::from_flags(wp);
            let speed=(lp as u32&0xffff).clamp(50,200);let smoothing=((lp as u32>>16)&0xffff).clamp(40,400);
            v.active.set(active);v.fine.set(fine);v.fluid.set(fluid);v.auto.set(auto);v.speed.set(speed);v.smoothing.set(smoothing);
            for (id,s,enabled) in [
                (TOGGLE,if active{"Disable smoothing"}else{"Enable smoothing"},true),
                (FINE,if fine{"Fine wheel steps: on"}else{"Fine wheel steps: off"},true),
                (AUTOSTART,auto.label(),auto!=Auto::Unavailable),
                (PROFILE_CLASSIC,if fluid{"Classic"}else{"Classic (selected)"},!active),
                (PROFILE_FLUID,if fluid{"Fluid (experimental, selected)"}else{"Fluid (experimental)"},!active),
            ]{
                let c=GetDlgItem(hwnd,id as i32);
                if !enabled&&GetFocus()==c{SetFocus(GetDlgItem(hwnd,TOGGLE as i32));}
                SetWindowTextW(c,wide(s).as_ptr());EnableWindow(c,i32::from(enabled));InvalidateRect(c,null(),0);
            }
            for (id,value) in [(SLIDER_SPEED,speed),(SLIDER_SMOOTH,smoothing)]{
                let c=GetDlgItem(hwnd,id as i32);
                if SendMessageW(c,TBM_GETPOS,0,0)!=value as isize{SendMessageW(c,TBM_SETPOS,1,value as isize);InvalidateRect(c,null(),0);}
            }
            InvalidateRect(hwnd,null(),0);return 0;
        }
        WM_DPICHANGED if lp!=0=>{
            if let Some(v)=view.as_ref(){relayout(hwnd,v,Some(*(lp as *const RECT)),(wp&0xffff) as u32,true);return 0;}
        }
        WM_SYSCOLORCHANGE|WM_THEMECHANGED=>{if let Some(v)=view.as_ref(){refresh_frame(hwnd,v);}}
        WM_SETTINGCHANGE=>{if let Some(v)=view.as_ref(){refresh_frame(hwnd,v);relayout(hwnd,v,None,GetDpiForWindow(hwnd),false);}}
        WM_DISPLAYCHANGE=>{if let Some(v)=view.as_ref(){relayout(hwnd,v,None,GetDpiForWindow(hwnd),false);}}
        WM_ENTERSIZEMOVE=>{if let Some(v)=view.as_ref(){v.moving.set(true);}}
        WM_EXITSIZEMOVE=>{if let Some(v)=view.as_ref(){v.moving.set(false);relayout(hwnd,v,None,GetDpiForWindow(hwnd),true);}}
        WM_WINDOWPOSCHANGED=>{
            let result=DefWindowProcW(hwnd,msg,wp,lp);
            if let Some(v)=view.as_ref(){
                if !v.moving.get()&&IsWindow(hwnd)!=0{relayout(hwnd,v,None,GetDpiForWindow(hwnd),false);}
            }
            return result;
        }
        WM_SIZE if wp==SIZE_MINIMIZED as usize=>{DestroyWindow(hwnd);return 0;}
        WM_CLOSE=>{DestroyWindow(hwnd);return 0;}
        WM_NCDESTROY=>remove_view(hwnd),
        _=>{}
    }
    DefWindowProcW(hwnd,msg,wp,lp)
}
pub fn pointer_message(msg:u32)->bool{matches!(msg,WM_NCCREATE|WM_NOTIFY|WM_DRAWITEM|WM_DPICHANGED)}

// Finish the first frame after the model has been applied. The parent uses
// WS_CLIPCHILDREN: painting only it does not paint unchanged labels, sliders
// and Exit. This runs once per explicit open, on our own GUI thread; no timer,
// external pointer-message exception or retained drawing buffer is needed.
pub unsafe fn paint_opened_window(hwnd:HWND){
    if hwnd.is_null()||settings_window()!=hwnd{return;}
    RedrawWindow(hwnd,null(),null_mut(),RDW_INVALIDATE|RDW_UPDATENOW|RDW_ALLCHILDREN);
}

pub unsafe fn open(owner:HWND)->Result<HWND,&'static str>{
    let existing=settings_window();
    if !existing.is_null(){ShowWindow(existing,SW_RESTORE);SetForegroundWindow(existing);return Ok(existing);}
    let instance=GetModuleHandleW(null());
    let controls=INITCOMMONCONTROLSEX{dwSize:std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,dwICC:ICC_BAR_CLASSES};
    if InitCommonControlsEx(&controls)==0{return Err("Could not initialize the sliders.");}
    let class_name=wide(CLASS_NAME);
    let class=WNDCLASSW{lpfnWndProc:Some(proc),hInstance:instance,lpszClassName:class_name.as_ptr(),
        hCursor:LoadCursorW(null_mut(),IDC_ARROW),hIcon:LoadIconW(instance,1usize as _),..std::mem::zeroed()};
    if RegisterClassW(&class)==0&&GetLastError()!=1410{return Err("Could not register the settings window class.");}
    let v=Rc::new(View{owner,speed:Cell::new(100),smoothing:Cell::new(160),fluid:Cell::new(false),
        active:Cell::new(false),fine:Cell::new(true),auto:Cell::new(Auto::Off),dpi:Cell::new(96),
        palette:Cell::new(Palette::system()),fonts:RefCell::new(Rc::new(Fonts::new(96))),
        layout_key:Cell::new(None),layout_busy:Cell::new(false),layout_ready:Cell::new(false),moving:Cell::new(false),
        caption_icon:RefCell::new(SmallIcon::default()),caption_size:Cell::new((0,0))});
    PENDING_VIEW.with(|s|*s.borrow_mut()=Some(v.clone()));
    let hwnd=CreateWindowExW(EX_STYLE,class_name.as_ptr(),wide("Clean Scroll 0.27").as_ptr(),STYLE,
        CW_USEDEFAULT,CW_USEDEFAULT,WIDTH+20,HEIGHT+42,owner,null_mut(),instance,null());
    drop(PENDING_VIEW.with(|s|s.borrow_mut().take()));
    if hwnd.is_null(){
        let old=LIVE_VIEW.with(|s|{let mut s=s.borrow_mut();if s.as_ref().is_some_and(|(_,live)|Rc::ptr_eq(live,&v)){s.take()}else{None}});
        drop(old);return Err("Could not open the settings window.");
    }
    if settings_window()!=hwnd{return Err("The settings window closed during creation.");}
    v.layout_ready.set(true);
    relayout(hwnd,&v,None,GetDpiForWindow(hwnd),true);refresh_frame(hwnd,&v);
    ShowWindow(hwnd,SW_SHOWNORMAL);SetForegroundWindow(hwnd);SetFocus(GetDlgItem(hwnd,TOGGLE as i32));
    Ok(hwnd)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn layout_fits_and_never_overlaps(){
        for d in [72,96,120,144,168,192,240,288]{
            for(i,(_,a))in LAYOUT.iter().enumerate(){let r=a.rect(d);
                assert!(r.left>=0&&r.top>=0&&r.right<=px(WIDTH,d)&&r.bottom<=px(HEIGHT,d));
                assert!(r.right>r.left&&r.bottom>r.top);
                let preview=PREVIEW.rect(d);
                assert!(r.right<=preview.left||r.left>=preview.right||r.bottom<=preview.top||r.top>=preview.bottom);
                for(_,other)in &LAYOUT[..i]{let s=other.rect(d);
                    assert!(r.right<=s.left||r.left>=s.right||r.bottom<=s.top||r.top>=s.bottom);}
            }
        }
    }
    #[test]fn small_work_area_fits(){
        assert_eq!(fitted_dpi(144,1000,1000),144);
        assert_eq!(fitted_dpi(192,1024,1120),192);
        let d=fitted_dpi(192,800,720);assert!(px(WIDTH,d)<=800&&px(HEIGHT,d)<=720&&d<192);
        assert_eq!(fitted_dpi(192,1,1),72);
    }
    #[test]fn explicit_profile_and_auto_states(){
        assert_eq!(tail_duration(false,160),480);assert_eq!(tail_duration(true,160),160);
        assert_eq!(Auto::from_flags(0),Auto::Off);assert_eq!(Auto::from_flags(4),Auto::On);
        assert_eq!(Auto::from_flags(32),Auto::Repair);assert_eq!(Auto::from_flags(8|32|4),Auto::Unavailable);
    }
    #[test]fn pointer_message_classification(){
        assert!(pointer_message(WM_NCCREATE));assert!(pointer_message(WM_NOTIFY));assert!(pointer_message(WM_DRAWITEM));
        assert!(pointer_message(WM_DPICHANGED));assert!(!pointer_message(WM_TIMER));
    }
    #[test]fn slider_notification_sources(){
        let proxy=SB_THUMBPOSITION as usize;
        assert!(slider_source_matches(proxy,0,123));
        assert!(slider_source_matches(0,123,123));
        assert!(!slider_source_matches(0,0,123));
        assert!(!slider_source_matches(proxy,321,123));
        assert!(!slider_source_matches(proxy,0,0));
    }
    #[test]fn labels_immediately_precede_sliders(){
        for (label,slider) in [(LABEL_SPEED,SLIDER_SPEED),(LABEL_SMOOTH,SLIDER_SMOOTH)]{
            assert!(LAYOUT.windows(2).any(|w|w[0].0==label&&w[1].0==slider));
        }
    }
    // Real native controls and messages; no mouse hook, registry writes or
    // external windows. Explicitly selected only on an isolated desktop.
    #[test]
    #[ignore = "Creates visible settings windows; requires an isolated interactive desktop."]
    fn live_native_settings_messages_and_lifetime(){
        use windows_sys::Win32::System::Threading::{GetCurrentProcess,GetGuiResources,GR_GDIOBJECTS,GR_USEROBJECTS};
        unsafe{
            struct Owner(HWND);
            impl Drop for Owner{
                fn drop(&mut self){unsafe{
                    let w=settings_window();
                    if !w.is_null(){DestroyWindow(w);}
                    DestroyWindow(self.0);
                }}
            }
            let owner=Owner(CreateWindowExW(0,wide("STATIC").as_ptr(),wide("Clean Scroll test owner").as_ptr(),
                WS_POPUP,0,0,1,1,null_mut(),null_mut(),GetModuleHandleW(null()),null()));
            assert!(!owner.0.is_null());
            assert!(settings_window().is_null());
            let w=open(owner.0).expect("native settings creation");
            let v=view_for(w).expect("settings view");
            for (label_id,slider_id,name) in [(LABEL_SPEED,SLIDER_SPEED,"Speed"),(LABEL_SMOOTH,SLIDER_SMOOTH,"Smoothing")]{
                let label=GetDlgItem(w,label_id as i32);
                let slider=GetDlgItem(w,slider_id as i32);
                assert!(!label.is_null()&&!slider.is_null());
                assert_eq!(GetWindow(slider,GW_HWNDPREV),label);
                assert_eq!(GetWindowLongPtrW(label,GWL_STYLE) as u32 & WS_TABSTOP,0);
                let mut buf=[0u16;64];
                let n=GetWindowTextW(label,buf.as_mut_ptr(),buf.len() as i32);
                assert_eq!(String::from_utf16_lossy(&buf[..n.max(0) as usize]),name);
            }
            let speed=GetDlgItem(w,SLIDER_SPEED as i32);
            let smooth=GetDlgItem(w,SLIDER_SMOOTH as i32);
            let pop=||crate::MAILBOX.with(|m|m.borrow_mut().pop());
            assert_eq!(pop(),None);
            SendMessageW(speed,TBM_SETPOS,1,150);
            SendMessageW(w,WM_HSCROLL,SB_THUMBPOSITION as usize|(999<<16),0);
            assert_eq!(pop(),Some(Event::Value(SLIDER_SPEED,150)));
            assert_eq!(v.speed.get(),150);
            assert_eq!(pop(),None);
            SendMessageW(smooth,TBM_SETPOS,1,240);
            SendMessageW(w,WM_HSCROLL,SB_THUMBPOSITION as usize,owner.0 as isize);
            assert_eq!(pop(),None);
            SendMessageW(w,WM_HSCROLL,SB_THUMBPOSITION as usize,0);
            assert_eq!(pop(),Some(Event::Value(SLIDER_SMOOTH,240)));
            assert_eq!(v.smoothing.get(),240);
            SendMessageW(speed,TBM_SETPOS,1,125);
            SendMessageW(w,WM_HSCROLL,SB_THUMBPOSITION as usize,speed as isize);
            assert_eq!(pop(),Some(Event::Value(SLIDER_SPEED,125)));
            assert_eq!(pop(),None);
            // Model refresh must not cause another input event.
            SendMessageW(w,UI_REFRESH,2,((160u32<<16)|100) as isize);
            assert_eq!(SendMessageW(speed,TBM_GETPOS,0,0),100);
            assert_eq!(SendMessageW(smooth,TBM_GETPOS,0,0),160);
            assert_eq!(pop(),None);
            // Force dirty children that UI_REFRESH does not otherwise redraw
            // when their values are unchanged. The open path must paint all of
            // them before returning to the input loop, not just the parent.
            for (id,_) in LAYOUT{InvalidateRect(GetDlgItem(w,id as i32),null(),0);}
            paint_opened_window(w);
            assert_eq!(GetUpdateRect(w,null_mut(),0),0);
            for (id,_) in LAYOUT{
                assert_eq!(GetUpdateRect(GetDlgItem(w,id as i32),null_mut(),0),0,"unpainted control {id}");
            }
            // Exercise the new print path on the actual native controls
            // with a private memory DC. It must paint non-uniform content
            // without relying on pointer-bearing owner-draw notifications.
            for id in [TOGGLE,FINE,AUTOSTART,PROFILE_CLASSIC,PROFILE_FLUID,QUIT,SLIDER_SPEED,SLIDER_SMOOTH]{
                let c=GetDlgItem(w,id as i32);
                let mut rect=RECT::default();assert_ne!(GetClientRect(c,&mut rect),0);
                let screen=GetDC(c);assert!(!screen.is_null());
                let mem=CreateCompatibleDC(screen);assert!(!mem.is_null());
                let bitmap=CreateCompatibleBitmap(screen,rect.right,rect.bottom);assert!(!bitmap.is_null());
                let old=SelectObject(mem,bitmap as _);
                fill(mem,rect,rgb(219,17,212));
                SendMessageW(c,WM_PRINTCLIENT,mem as usize,PRF_CLIENT as isize);
                let first=GetPixel(mem,1,1);
                assert_ne!(first,0xffffffff);
                assert_ne!(first,rgb(219,17,212),"unpainted {id}");
                let mut varied=false;
                'pixels: for y in 2..rect.bottom-2{
                    for x in 2..rect.right-2{
                        if GetPixel(mem,x,y)!=first{varied=true;break 'pixels;}
                    }
                }
                SelectObject(mem,old);DeleteObject(bitmap as _);DeleteDC(mem);ReleaseDC(c,screen);
                assert!(varied,"uniform print output {id}");
            }
            drop(v);
            assert_ne!(DestroyWindow(w),0);
            assert!(settings_window().is_null());
            let counts=||{
                let p=GetCurrentProcess();
                (GetGuiResources(p,GR_GDIOBJECTS),GetGuiResources(p,GR_USEROBJECTS))
            };
            let mut warm=(0,0);
            for cycle in 1..=100{
                let window=open(owner.0).expect("reopen");
                let view=view_for(window).expect("reopened view");
                // Refresh the actual monitor geometry and colors, without
                // changing desktop settings or fabricating DPI broadcasts.
                relayout(window,&view,None,GetDpiForWindow(window),true);
                refresh_frame(window,&view);
                UpdateWindow(window);
                drop(view);
                assert_ne!(DestroyWindow(window),0);
                assert!(settings_window().is_null());
                // Drain our thread's posted wake and paint messages, not
                // any other application's queue.
                let mut msg=MSG::default();
                while PeekMessageW(&mut msg,null_mut(),0,0,PM_REMOVE)!=0{
                    if msg.message!=WM_QUIT&&!pointer_message(msg.message){
                        TranslateMessage(&msg);DispatchMessageW(&msg);
                    }
                }
                if cycle==10{warm=counts();}
                if cycle==50||cycle==100{
                    let now=counts();
                    println!("native closed-window objects: cycle={cycle}, warm={warm:?}, now={now:?}");
                    // A small fixed tolerance for native lazy caches, not a
                    // claim of long-term leak freedom.
                    assert!(now.0<=warm.0+2&&now.1<=warm.1+2);
                }
            }
        }
    }
    #[test]fn text_contrast(){
        fn lum(c:u32)->f64{let channel=|shift:u32|{let n=f64::from((c>>shift)&255)/255.0;
            if n<=0.04045{n/12.92}else{((n+0.055)/1.055).powf(2.4)}};channel(0)*0.2126+channel(8)*0.7152+channel(16)*0.0722}
        let contrast=|a,b|{let a=lum(a);let b=lum(b);(a.max(b)+0.05)/(a.min(b)+0.05)};
        let p=Palette::dark();for bg in [p.bg,p.surface,p.raised,p.selected,p.pressed]{
            assert!(contrast(p.text,bg)>=4.5);assert!(contrast(p.muted,bg)>=4.5);}
        assert!(contrast(p.on_accent,p.accent)>=4.5);
    }
}
