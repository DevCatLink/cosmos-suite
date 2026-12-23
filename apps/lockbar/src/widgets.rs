windows_core::imp::define_winrt_interface!(
    IWidgetActionInvokedArgs,
    IWidgetActionInvokedArgs_Vtbl,
    0xc593cc57_04b9_52ca_88ad_46fea21ea340,
    b"Microsoft.Windows.Widgets.Providers.IWidgetActionInvokedArgs"
);
#[repr(C)]
pub struct IWidgetActionInvokedArgs_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub WidgetContext: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub Verb: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub Data: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub CustomState: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetContext,
    IWidgetContext_Vtbl,
    0x903c518b_40bc_5bc6_88f7_af9d81c0cdc1,
    b"Microsoft.Windows.Widgets.Providers.IWidgetContext"
);
#[repr(C)]
pub struct IWidgetContext_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub Id: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub DefinitionId: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub Size:
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut WidgetSize) -> windows_core::HRESULT,
    pub IsActive:
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut bool) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetContextChangedArgs,
    IWidgetContextChangedArgs_Vtbl,
    0x2c226d54_2252_576b_a197_370b28d25c2f,
    b"Microsoft.Windows.Widgets.Providers.IWidgetContextChangedArgs"
);
#[repr(C)]
pub struct IWidgetContextChangedArgs_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub WidgetContext: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetInfo,
    IWidgetInfo_Vtbl,
    0xcea11f42_a020_5db5_89e2_b7dece4ae5cb,
    b"Microsoft.Windows.Widgets.Providers.IWidgetInfo"
);
#[repr(C)]
pub struct IWidgetInfo_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub WidgetContext: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub Template: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub Data: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub CustomState: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub LastUpdateTime: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut windows_time::DateTime,
    ) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetInfo2,
    IWidgetInfo2_Vtbl,
    0x081b0a6f_d784_5408_bb29_252fef2926d4,
    b"Microsoft.Windows.Widgets.Providers.IWidgetInfo2"
);
#[repr(C)]
pub struct IWidgetInfo2_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub IsPlaceholderContent:
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut bool) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetInfo3,
    IWidgetInfo3_Vtbl,
    0x965538cd_289d_54ab_916e_9315ebf97ea4,
    b"Microsoft.Windows.Widgets.Providers.IWidgetInfo3"
);
#[repr(C)]
pub struct IWidgetInfo3_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub Rank: unsafe extern "system" fn(*mut core::ffi::c_void, *mut i32) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetManager,
    IWidgetManager_Vtbl,
    0x71cb10c0_671e_48e3_b995_207940397123,
    b"Microsoft.Windows.Widgets.Providers.IWidgetManager"
);
windows_core::imp::interface_hierarchy!(
    IWidgetManager,
    windows_core::IUnknown,
    windows_core::IInspectable
);
impl IWidgetManager {
    pub fn UpdateWidget<P0>(&self, widgetupdaterequestoptions: P0) -> windows_core::Result<()>
    where
        P0: windows_core::Param<WidgetUpdateRequestOptions>,
    {
        unsafe {
            (windows_core::Interface::vtable(self).UpdateWidget)(
                windows_core::Interface::as_raw(self),
                widgetupdaterequestoptions.param().abi(),
            )
            .ok()
        }
    }
    pub fn GetWidgetIds(&self) -> windows_core::Result<windows_core::Array<windows_core::HSTRING>> {
        unsafe {
            let mut result__ = core::ptr::null_mut();
            let mut result_size__ = 0;
            (windows_core::Interface::vtable(self).GetWidgetIds)(
                windows_core::Interface::as_raw(self),
                &mut result_size__,
                &mut result__,
            )
            .map(|| {
                windows_core::Array::<windows_core::HSTRING>::from_raw_parts(
                    result__.cast(),
                    result_size__,
                )
            })
        }
    }
    pub fn GetWidgetInfo(
        &self,
        widgetid: &windows_core::HSTRING,
    ) -> windows_core::Result<WidgetInfo> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).GetWidgetInfo)(
                windows_core::Interface::as_raw(self),
                core::mem::transmute_copy(widgetid),
                &mut result__,
            )
            .and_then(|| windows_core::imp::from_abi(result__))
        }
    }
    pub fn GetWidgetInfos(&self) -> windows_core::Result<windows_core::Array<WidgetInfo>> {
        unsafe {
            let mut result__ = core::ptr::null_mut();
            let mut result_size__ = 0;
            (windows_core::Interface::vtable(self).GetWidgetInfos)(
                windows_core::Interface::as_raw(self),
                &mut result_size__,
                &mut result__,
            )
            .map(|| {
                windows_core::Array::<WidgetInfo>::from_raw_parts(result__.cast(), result_size__)
            })
        }
    }
    pub fn DeleteWidget(&self, widgetid: &windows_core::HSTRING) -> windows_core::Result<()> {
        unsafe {
            (windows_core::Interface::vtable(self).DeleteWidget)(
                windows_core::Interface::as_raw(self),
                core::mem::transmute_copy(widgetid),
            )
            .ok()
        }
    }
}
#[repr(C)]
pub struct IWidgetManager_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub UpdateWidget: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub GetWidgetIds: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut u32,
        *mut *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub GetWidgetInfo: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub GetWidgetInfos: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut u32,
        *mut *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub DeleteWidget: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetManager2,
    IWidgetManager2_Vtbl,
    0x55c65a27_8845_406c_9ee1_1e79f0556bef,
    b"Microsoft.Windows.Widgets.Providers.IWidgetManager2"
);
windows_core::imp::interface_hierarchy!(
    IWidgetManager2,
    windows_core::IUnknown,
    windows_core::IInspectable
);
impl IWidgetManager2 {
    pub fn SendMessageToContent(
        &self,
        widgetid: &windows_core::HSTRING,
        message: &windows_core::HSTRING,
    ) -> windows_core::Result<()> {
        unsafe {
            (windows_core::Interface::vtable(self).SendMessageToContent)(
                windows_core::Interface::as_raw(self),
                core::mem::transmute_copy(widgetid),
                core::mem::transmute_copy(message),
            )
            .ok()
        }
    }
}
#[repr(C)]
pub struct IWidgetManager2_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub SendMessageToContent: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetManagerStatics,
    IWidgetManagerStatics_Vtbl,
    0x7f233b06_28e5_5e2b_8c04_a4fa747c28c7,
    b"Microsoft.Windows.Widgets.Providers.IWidgetManagerStatics"
);
#[repr(C)]
pub struct IWidgetManagerStatics_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub GetDefault: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetProvider,
    IWidgetProvider_Vtbl,
    0x5c5774cc_72a0_452d_b9ed_075c0dd25eed,
    b"Microsoft.Windows.Widgets.Providers.IWidgetProvider"
);
windows_core::imp::interface_hierarchy!(
    IWidgetProvider,
    windows_core::IUnknown,
    windows_core::IInspectable
);
impl IWidgetProvider {
    pub fn CreateWidget<P0>(&self, widgetcontext: P0) -> windows_core::Result<()>
    where
        P0: windows_core::Param<WidgetContext>,
    {
        unsafe {
            (windows_core::Interface::vtable(self).CreateWidget)(
                windows_core::Interface::as_raw(self),
                widgetcontext.param().abi(),
            )
            .ok()
        }
    }
    pub fn DeleteWidget(
        &self,
        widgetid: &windows_core::HSTRING,
        customstate: &windows_core::HSTRING,
    ) -> windows_core::Result<()> {
        unsafe {
            (windows_core::Interface::vtable(self).DeleteWidget)(
                windows_core::Interface::as_raw(self),
                core::mem::transmute_copy(widgetid),
                core::mem::transmute_copy(customstate),
            )
            .ok()
        }
    }
    pub fn OnActionInvoked<P0>(&self, actioninvokedargs: P0) -> windows_core::Result<()>
    where
        P0: windows_core::Param<WidgetActionInvokedArgs>,
    {
        unsafe {
            (windows_core::Interface::vtable(self).OnActionInvoked)(
                windows_core::Interface::as_raw(self),
                actioninvokedargs.param().abi(),
            )
            .ok()
        }
    }
    pub fn OnWidgetContextChanged<P0>(&self, contextchangedargs: P0) -> windows_core::Result<()>
    where
        P0: windows_core::Param<WidgetContextChangedArgs>,
    {
        unsafe {
            (windows_core::Interface::vtable(self).OnWidgetContextChanged)(
                windows_core::Interface::as_raw(self),
                contextchangedargs.param().abi(),
            )
            .ok()
        }
    }
    pub fn Activate<P0>(&self, widgetcontext: P0) -> windows_core::Result<()>
    where
        P0: windows_core::Param<WidgetContext>,
    {
        unsafe {
            (windows_core::Interface::vtable(self).Activate)(
                windows_core::Interface::as_raw(self),
                widgetcontext.param().abi(),
            )
            .ok()
        }
    }
    pub fn Deactivate(&self, widgetid: &windows_core::HSTRING) -> windows_core::Result<()> {
        unsafe {
            (windows_core::Interface::vtable(self).Deactivate)(
                windows_core::Interface::as_raw(self),
                core::mem::transmute_copy(widgetid),
            )
            .ok()
        }
    }
}
impl windows_core::RuntimeName for IWidgetProvider {
    const NAME: &'static str = "Microsoft.Windows.Widgets.Providers.IWidgetProvider";
}
pub trait IWidgetProvider_Impl: windows_core::IUnknownImpl {
    fn CreateWidget(
        &self,
        widgetContext: windows_core::Ref<WidgetContext>,
    ) -> windows_core::Result<()>;
    fn DeleteWidget(
        &self,
        widgetId: &windows_core::HSTRING,
        customState: &windows_core::HSTRING,
    ) -> windows_core::Result<()>;
    fn OnActionInvoked(
        &self,
        actionInvokedArgs: windows_core::Ref<WidgetActionInvokedArgs>,
    ) -> windows_core::Result<()>;
    fn OnWidgetContextChanged(
        &self,
        contextChangedArgs: windows_core::Ref<WidgetContextChangedArgs>,
    ) -> windows_core::Result<()>;
    fn Activate(&self, widgetContext: windows_core::Ref<WidgetContext>)
    -> windows_core::Result<()>;
    fn Deactivate(&self, widgetId: &windows_core::HSTRING) -> windows_core::Result<()>;
}
impl IWidgetProvider_Vtbl {
    pub const fn new<Identity: IWidgetProvider_Impl, const OFFSET: isize>() -> Self {
        unsafe extern "system" fn CreateWidget<
            Identity: IWidgetProvider_Impl,
            const OFFSET: isize,
        >(
            this: *mut core::ffi::c_void,
            widgetcontext: *mut core::ffi::c_void,
        ) -> windows_core::HRESULT {
            unsafe {
                let this: &Identity =
                    &*((this as *const *const ()).offset(OFFSET) as *const Identity);
                IWidgetProvider_Impl::CreateWidget(this, core::mem::transmute_copy(&widgetcontext))
                    .into()
            }
        }
        unsafe extern "system" fn DeleteWidget<
            Identity: IWidgetProvider_Impl,
            const OFFSET: isize,
        >(
            this: *mut core::ffi::c_void,
            widgetid: *mut core::ffi::c_void,
            customstate: *mut core::ffi::c_void,
        ) -> windows_core::HRESULT {
            unsafe {
                let this: &Identity =
                    &*((this as *const *const ()).offset(OFFSET) as *const Identity);
                IWidgetProvider_Impl::DeleteWidget(
                    this,
                    &*(&raw const widgetid).cast(),
                    &*(&raw const customstate).cast(),
                )
                .into()
            }
        }
        unsafe extern "system" fn OnActionInvoked<
            Identity: IWidgetProvider_Impl,
            const OFFSET: isize,
        >(
            this: *mut core::ffi::c_void,
            actioninvokedargs: *mut core::ffi::c_void,
        ) -> windows_core::HRESULT {
            unsafe {
                let this: &Identity =
                    &*((this as *const *const ()).offset(OFFSET) as *const Identity);
                IWidgetProvider_Impl::OnActionInvoked(
                    this,
                    core::mem::transmute_copy(&actioninvokedargs),
                )
                .into()
            }
        }
        unsafe extern "system" fn OnWidgetContextChanged<
            Identity: IWidgetProvider_Impl,
            const OFFSET: isize,
        >(
            this: *mut core::ffi::c_void,
            contextchangedargs: *mut core::ffi::c_void,
        ) -> windows_core::HRESULT {
            unsafe {
                let this: &Identity =
                    &*((this as *const *const ()).offset(OFFSET) as *const Identity);
                IWidgetProvider_Impl::OnWidgetContextChanged(
                    this,
                    core::mem::transmute_copy(&contextchangedargs),
                )
                .into()
            }
        }
        unsafe extern "system" fn Activate<Identity: IWidgetProvider_Impl, const OFFSET: isize>(
            this: *mut core::ffi::c_void,
            widgetcontext: *mut core::ffi::c_void,
        ) -> windows_core::HRESULT {
            unsafe {
                let this: &Identity =
                    &*((this as *const *const ()).offset(OFFSET) as *const Identity);
                IWidgetProvider_Impl::Activate(this, core::mem::transmute_copy(&widgetcontext))
                    .into()
            }
        }
        unsafe extern "system" fn Deactivate<
            Identity: IWidgetProvider_Impl,
            const OFFSET: isize,
        >(
            this: *mut core::ffi::c_void,
            widgetid: *mut core::ffi::c_void,
        ) -> windows_core::HRESULT {
            unsafe {
                let this: &Identity =
                    &*((this as *const *const ()).offset(OFFSET) as *const Identity);
                IWidgetProvider_Impl::Deactivate(this, &*(&raw const widgetid).cast()).into()
            }
        }
        Self {
            base__: windows_core::IInspectable_Vtbl::new::<Identity, OFFSET>(),
            CreateWidget: CreateWidget::<Identity, OFFSET>,
            DeleteWidget: DeleteWidget::<Identity, OFFSET>,
            OnActionInvoked: OnActionInvoked::<Identity, OFFSET>,
            OnWidgetContextChanged: OnWidgetContextChanged::<Identity, OFFSET>,
            Activate: Activate::<Identity, OFFSET>,
            Deactivate: Deactivate::<Identity, OFFSET>,
        }
    }
    pub fn matches(iid: &windows_core::GUID) -> bool {
        iid == &<IWidgetProvider as windows_core::Interface>::IID
    }
}
#[repr(C)]
pub struct IWidgetProvider_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub CreateWidget: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub DeleteWidget: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub OnActionInvoked: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub OnWidgetContextChanged: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub Activate: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub Deactivate: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetUpdateRequestOptions,
    IWidgetUpdateRequestOptions_Vtbl,
    0xb09ca8f7_7424_5687_baaf_7dd6fa639672,
    b"Microsoft.Windows.Widgets.Providers.IWidgetUpdateRequestOptions"
);
#[repr(C)]
pub struct IWidgetUpdateRequestOptions_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub WidgetId: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub Template: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub SetTemplate: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub Data: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub SetData: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub CustomState: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub SetCustomState: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetUpdateRequestOptions2,
    IWidgetUpdateRequestOptions2_Vtbl,
    0x77c4efc4_38f3_57a5_aba1_f83f257b899e,
    b"Microsoft.Windows.Widgets.Providers.IWidgetUpdateRequestOptions2"
);
#[repr(C)]
pub struct IWidgetUpdateRequestOptions2_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub IsPlaceholderContent: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub SetIsPlaceholderContent: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetUpdateRequestOptions3,
    IWidgetUpdateRequestOptions3_Vtbl,
    0xa78e2a8b_a26c_596a_ade3_db8f4c72fe02,
    b"Microsoft.Windows.Widgets.Providers.IWidgetUpdateRequestOptions3"
);
#[repr(C)]
pub struct IWidgetUpdateRequestOptions3_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub Rank: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
    pub SetRank: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetUpdateRequestOptionsFactory,
    IWidgetUpdateRequestOptionsFactory_Vtbl,
    0xe0e00af8_1d10_57a8_9419_3f568e854daa,
    b"Microsoft.Windows.Widgets.Providers.IWidgetUpdateRequestOptionsFactory"
);
#[repr(C)]
pub struct IWidgetUpdateRequestOptionsFactory_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub CreateInstance: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
windows_core::imp::define_winrt_interface!(
    IWidgetUpdateRequestOptionsStatics,
    IWidgetUpdateRequestOptionsStatics_Vtbl,
    0x4645b5e3_d332_5d11_82f0_3607e5df6018,
    b"Microsoft.Windows.Widgets.Providers.IWidgetUpdateRequestOptionsStatics"
);
#[repr(C)]
pub struct IWidgetUpdateRequestOptionsStatics_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub UnsetValue: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
#[repr(transparent)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WidgetActionInvokedArgs(windows_core::IUnknown);
windows_core::imp::interface_hierarchy!(
    WidgetActionInvokedArgs,
    windows_core::IUnknown,
    windows_core::IInspectable
);
impl WidgetActionInvokedArgs {
    pub fn WidgetContext(&self) -> windows_core::Result<WidgetContext> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).WidgetContext)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .and_then(|| windows_core::imp::from_abi(result__))
        }
    }
    pub fn Verb(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).Verb)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
    pub fn Data(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).Data)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
    pub fn CustomState(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).CustomState)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
}
impl windows_core::RuntimeType for WidgetActionInvokedArgs {
    const SIGNATURE: windows_core::imp::ConstBuffer =
        windows_core::imp::ConstBuffer::for_class::<Self, IWidgetActionInvokedArgs>();
}
unsafe impl windows_core::Interface for WidgetActionInvokedArgs {
    type Vtable = <IWidgetActionInvokedArgs as windows_core::Interface>::Vtable;
    const IID: windows_core::GUID = <IWidgetActionInvokedArgs as windows_core::Interface>::IID;
    const INSPECTABLE: bool = true;
}
impl windows_core::RuntimeName for WidgetActionInvokedArgs {
    const NAME: &'static str = "Microsoft.Windows.Widgets.Providers.WidgetActionInvokedArgs";
}
unsafe impl Send for WidgetActionInvokedArgs {}
unsafe impl Sync for WidgetActionInvokedArgs {}
#[repr(transparent)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WidgetContext(windows_core::IUnknown);
windows_core::imp::interface_hierarchy!(
    WidgetContext,
    windows_core::IUnknown,
    windows_core::IInspectable
);
impl WidgetContext {
    pub fn Id(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).Id)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
    pub fn DefinitionId(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).DefinitionId)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
    pub fn Size(&self) -> windows_core::Result<WidgetSize> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).Size)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| result__)
        }
    }
    pub fn IsActive(&self) -> windows_core::Result<bool> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).IsActive)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| result__)
        }
    }
}
impl windows_core::RuntimeType for WidgetContext {
    const SIGNATURE: windows_core::imp::ConstBuffer =
        windows_core::imp::ConstBuffer::for_class::<Self, IWidgetContext>();
}
unsafe impl windows_core::Interface for WidgetContext {
    type Vtable = <IWidgetContext as windows_core::Interface>::Vtable;
    const IID: windows_core::GUID = <IWidgetContext as windows_core::Interface>::IID;
    const INSPECTABLE: bool = true;
}
impl windows_core::RuntimeName for WidgetContext {
    const NAME: &'static str = "Microsoft.Windows.Widgets.Providers.WidgetContext";
}
unsafe impl Send for WidgetContext {}
unsafe impl Sync for WidgetContext {}
#[repr(transparent)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WidgetContextChangedArgs(windows_core::IUnknown);
windows_core::imp::interface_hierarchy!(
    WidgetContextChangedArgs,
    windows_core::IUnknown,
    windows_core::IInspectable
);
impl WidgetContextChangedArgs {
    pub fn WidgetContext(&self) -> windows_core::Result<WidgetContext> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).WidgetContext)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .and_then(|| windows_core::imp::from_abi(result__))
        }
    }
}
impl windows_core::RuntimeType for WidgetContextChangedArgs {
    const SIGNATURE: windows_core::imp::ConstBuffer =
        windows_core::imp::ConstBuffer::for_class::<Self, IWidgetContextChangedArgs>();
}
unsafe impl windows_core::Interface for WidgetContextChangedArgs {
    type Vtable = <IWidgetContextChangedArgs as windows_core::Interface>::Vtable;
    const IID: windows_core::GUID = <IWidgetContextChangedArgs as windows_core::Interface>::IID;
    const INSPECTABLE: bool = true;
}
impl windows_core::RuntimeName for WidgetContextChangedArgs {
    const NAME: &'static str = "Microsoft.Windows.Widgets.Providers.WidgetContextChangedArgs";
}
unsafe impl Send for WidgetContextChangedArgs {}
unsafe impl Sync for WidgetContextChangedArgs {}
#[repr(transparent)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WidgetInfo(windows_core::IUnknown);
windows_core::imp::interface_hierarchy!(
    WidgetInfo,
    windows_core::IUnknown,
    windows_core::IInspectable
);
impl WidgetInfo {
    pub fn WidgetContext(&self) -> windows_core::Result<WidgetContext> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).WidgetContext)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .and_then(|| windows_core::imp::from_abi(result__))
        }
    }
    pub fn Template(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).Template)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
    pub fn Data(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).Data)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
    pub fn CustomState(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).CustomState)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
    pub fn LastUpdateTime(&self) -> windows_core::Result<windows_time::DateTime> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).LastUpdateTime)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| result__)
        }
    }
    pub fn IsPlaceholderContent(&self) -> windows_core::Result<bool> {
        let this = &windows_core::Interface::cast::<IWidgetInfo2>(self)?;
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(this).IsPlaceholderContent)(
                windows_core::Interface::as_raw(this),
                &mut result__,
            )
            .map(|| result__)
        }
    }
    pub fn Rank(&self) -> windows_core::Result<i32> {
        let this = &windows_core::Interface::cast::<IWidgetInfo3>(self)?;
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(this).Rank)(
                windows_core::Interface::as_raw(this),
                &mut result__,
            )
            .map(|| result__)
        }
    }
}
impl windows_core::RuntimeType for WidgetInfo {
    const SIGNATURE: windows_core::imp::ConstBuffer =
        windows_core::imp::ConstBuffer::for_class::<Self, IWidgetInfo>();
}
unsafe impl windows_core::Interface for WidgetInfo {
    type Vtable = <IWidgetInfo as windows_core::Interface>::Vtable;
    const IID: windows_core::GUID = <IWidgetInfo as windows_core::Interface>::IID;
    const INSPECTABLE: bool = true;
}
impl windows_core::RuntimeName for WidgetInfo {
    const NAME: &'static str = "Microsoft.Windows.Widgets.Providers.WidgetInfo";
}
unsafe impl Send for WidgetInfo {}
unsafe impl Sync for WidgetInfo {}
#[repr(transparent)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WidgetManager(windows_core::IUnknown);
windows_core::imp::interface_hierarchy!(
    WidgetManager,
    windows_core::IUnknown,
    windows_core::IInspectable,
    IWidgetManager
);
windows_core::imp::required_hierarchy!(WidgetManager, IWidgetManager2);
impl WidgetManager {
    pub fn UpdateWidget<P0>(&self, widgetupdaterequestoptions: P0) -> windows_core::Result<()>
    where
        P0: windows_core::Param<WidgetUpdateRequestOptions>,
    {
        unsafe {
            (windows_core::Interface::vtable(self).UpdateWidget)(
                windows_core::Interface::as_raw(self),
                widgetupdaterequestoptions.param().abi(),
            )
            .ok()
        }
    }
    pub fn GetWidgetIds(&self) -> windows_core::Result<windows_core::Array<windows_core::HSTRING>> {
        unsafe {
            let mut result__ = core::ptr::null_mut();
            let mut result_size__ = 0;
            (windows_core::Interface::vtable(self).GetWidgetIds)(
                windows_core::Interface::as_raw(self),
                &mut result_size__,
                &mut result__,
            )
            .map(|| {
                windows_core::Array::<windows_core::HSTRING>::from_raw_parts(
                    result__.cast(),
                    result_size__,
                )
            })
        }
    }
    pub fn GetWidgetInfo(
        &self,
        widgetid: &windows_core::HSTRING,
    ) -> windows_core::Result<WidgetInfo> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).GetWidgetInfo)(
                windows_core::Interface::as_raw(self),
                core::mem::transmute_copy(widgetid),
                &mut result__,
            )
            .and_then(|| windows_core::imp::from_abi(result__))
        }
    }
    pub fn GetWidgetInfos(&self) -> windows_core::Result<windows_core::Array<WidgetInfo>> {
        unsafe {
            let mut result__ = core::ptr::null_mut();
            let mut result_size__ = 0;
            (windows_core::Interface::vtable(self).GetWidgetInfos)(
                windows_core::Interface::as_raw(self),
                &mut result_size__,
                &mut result__,
            )
            .map(|| {
                windows_core::Array::<WidgetInfo>::from_raw_parts(result__.cast(), result_size__)
            })
        }
    }
    pub fn DeleteWidget(&self, widgetid: &windows_core::HSTRING) -> windows_core::Result<()> {
        unsafe {
            (windows_core::Interface::vtable(self).DeleteWidget)(
                windows_core::Interface::as_raw(self),
                core::mem::transmute_copy(widgetid),
            )
            .ok()
        }
    }
    pub fn SendMessageToContent(
        &self,
        widgetid: &windows_core::HSTRING,
        message: &windows_core::HSTRING,
    ) -> windows_core::Result<()> {
        let this = &windows_core::Interface::cast::<IWidgetManager2>(self)?;
        unsafe {
            (windows_core::Interface::vtable(this).SendMessageToContent)(
                windows_core::Interface::as_raw(this),
                core::mem::transmute_copy(widgetid),
                core::mem::transmute_copy(message),
            )
            .ok()
        }
    }
    pub fn GetDefault() -> windows_core::Result<Self> {
        Self::IWidgetManagerStatics(|this| unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(this).GetDefault)(
                windows_core::Interface::as_raw(this),
                &mut result__,
            )
            .and_then(|| windows_core::imp::from_abi(result__))
        })
    }
    fn IWidgetManagerStatics<R, F: FnOnce(&IWidgetManagerStatics) -> windows_core::Result<R>>(
        callback: F,
    ) -> windows_core::Result<R> {
        static SHARED: windows_core::imp::FactoryCache<WidgetManager, IWidgetManagerStatics> =
            windows_core::imp::FactoryCache::new();
        SHARED.call(callback)
    }
}
impl windows_core::RuntimeType for WidgetManager {
    const SIGNATURE: windows_core::imp::ConstBuffer =
        windows_core::imp::ConstBuffer::for_class::<Self, IWidgetManager>();
}
unsafe impl windows_core::Interface for WidgetManager {
    type Vtable = <IWidgetManager as windows_core::Interface>::Vtable;
    const IID: windows_core::GUID = <IWidgetManager as windows_core::Interface>::IID;
    const INSPECTABLE: bool = true;
}
impl windows_core::RuntimeName for WidgetManager {
    const NAME: &'static str = "Microsoft.Windows.Widgets.Providers.WidgetManager";
}
unsafe impl Send for WidgetManager {}
unsafe impl Sync for WidgetManager {}
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WidgetSize(pub i32);
impl WidgetSize {
    pub const Small: Self = Self(0);
    pub const Medium: Self = Self(1);
    pub const Large: Self = Self(2);
}
impl windows_core::imp::TypeKind for WidgetSize {
    type TypeKind = windows_core::imp::CopyType;
}
impl windows_core::RuntimeType for WidgetSize {
    const SIGNATURE: windows_core::imp::ConstBuffer = windows_core::imp::ConstBuffer::from_slice(
        b"enum(Microsoft.Windows.Widgets.WidgetSize;i4)",
    );
    const NAME: windows_core::imp::ConstBuffer =
        windows_core::imp::ConstBuffer::from_slice(b"Microsoft.Windows.Widgets.WidgetSize");
}
#[repr(transparent)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WidgetUpdateRequestOptions(windows_core::IUnknown);
windows_core::imp::interface_hierarchy!(
    WidgetUpdateRequestOptions,
    windows_core::IUnknown,
    windows_core::IInspectable
);
impl WidgetUpdateRequestOptions {
    pub fn WidgetId(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).WidgetId)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
    pub fn Template(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).Template)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
    pub fn SetTemplate(&self, value: &windows_core::HSTRING) -> windows_core::Result<()> {
        unsafe {
            (windows_core::Interface::vtable(self).SetTemplate)(
                windows_core::Interface::as_raw(self),
                core::mem::transmute_copy(value),
            )
            .ok()
        }
    }
    pub fn Data(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).Data)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
    pub fn SetData(&self, value: &windows_core::HSTRING) -> windows_core::Result<()> {
        unsafe {
            (windows_core::Interface::vtable(self).SetData)(
                windows_core::Interface::as_raw(self),
                core::mem::transmute_copy(value),
            )
            .ok()
        }
    }
    pub fn CustomState(&self) -> windows_core::Result<windows_core::HSTRING> {
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(self).CustomState)(
                windows_core::Interface::as_raw(self),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        }
    }
    pub fn SetCustomState(&self, value: &windows_core::HSTRING) -> windows_core::Result<()> {
        unsafe {
            (windows_core::Interface::vtable(self).SetCustomState)(
                windows_core::Interface::as_raw(self),
                core::mem::transmute_copy(value),
            )
            .ok()
        }
    }
    pub fn IsPlaceholderContent(&self) -> windows_core::Result<bool> {
        let this = &windows_core::Interface::cast::<IWidgetUpdateRequestOptions2>(self)?;
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(this).IsPlaceholderContent)(
                windows_core::Interface::as_raw(this),
                &mut result__,
            )
            .and_then(|| windows_core::imp::from_abi(result__))
            .and_then(|r__: windows_reference::IReference<bool>| r__.Value())
        }
    }
    pub fn SetIsPlaceholderContent(&self, value: Option<bool>) -> windows_core::Result<()> {
        let this = &windows_core::Interface::cast::<IWidgetUpdateRequestOptions2>(self)?;
        let value__ = value.map(<windows_reference::IReference<bool> as From<_>>::from);
        unsafe {
            (windows_core::Interface::vtable(this).SetIsPlaceholderContent)(
                windows_core::Interface::as_raw(this),
                windows_core::Param::param(value__.as_ref()).abi(),
            )
            .ok()
        }
    }
    pub fn Rank(&self) -> windows_core::Result<i32> {
        let this = &windows_core::Interface::cast::<IWidgetUpdateRequestOptions3>(self)?;
        unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(this).Rank)(
                windows_core::Interface::as_raw(this),
                &mut result__,
            )
            .and_then(|| windows_core::imp::from_abi(result__))
            .and_then(|r__: windows_reference::IReference<i32>| r__.Value())
        }
    }
    pub fn SetRank(&self, value: Option<i32>) -> windows_core::Result<()> {
        let this = &windows_core::Interface::cast::<IWidgetUpdateRequestOptions3>(self)?;
        let value__ = value.map(<windows_reference::IReference<i32> as From<_>>::from);
        unsafe {
            (windows_core::Interface::vtable(this).SetRank)(
                windows_core::Interface::as_raw(this),
                windows_core::Param::param(value__.as_ref()).abi(),
            )
            .ok()
        }
    }
    pub fn CreateInstance(widgetid: &windows_core::HSTRING) -> windows_core::Result<Self> {
        Self::IWidgetUpdateRequestOptionsFactory(|this| unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(this).CreateInstance)(
                windows_core::Interface::as_raw(this),
                core::mem::transmute_copy(widgetid),
                &mut result__,
            )
            .and_then(|| windows_core::imp::from_abi(result__))
        })
    }
    pub fn UnsetValue() -> windows_core::Result<windows_core::HSTRING> {
        Self::IWidgetUpdateRequestOptionsStatics(|this| unsafe {
            let mut result__ = core::mem::zeroed();
            (windows_core::Interface::vtable(this).UnsetValue)(
                windows_core::Interface::as_raw(this),
                &mut result__,
            )
            .map(|| core::mem::transmute(result__))
        })
    }
    fn IWidgetUpdateRequestOptionsFactory<
        R,
        F: FnOnce(&IWidgetUpdateRequestOptionsFactory) -> windows_core::Result<R>,
    >(
        callback: F,
    ) -> windows_core::Result<R> {
        static SHARED: windows_core::imp::FactoryCache<
            WidgetUpdateRequestOptions,
            IWidgetUpdateRequestOptionsFactory,
        > = windows_core::imp::FactoryCache::new();
        SHARED.call(callback)
    }
    fn IWidgetUpdateRequestOptionsStatics<
        R,
        F: FnOnce(&IWidgetUpdateRequestOptionsStatics) -> windows_core::Result<R>,
    >(
        callback: F,
    ) -> windows_core::Result<R> {
        static SHARED: windows_core::imp::FactoryCache<
            WidgetUpdateRequestOptions,
            IWidgetUpdateRequestOptionsStatics,
        > = windows_core::imp::FactoryCache::new();
        SHARED.call(callback)
    }
}
impl windows_core::RuntimeType for WidgetUpdateRequestOptions {
    const SIGNATURE: windows_core::imp::ConstBuffer =
        windows_core::imp::ConstBuffer::for_class::<Self, IWidgetUpdateRequestOptions>();
}
unsafe impl windows_core::Interface for WidgetUpdateRequestOptions {
    type Vtable = <IWidgetUpdateRequestOptions as windows_core::Interface>::Vtable;
    const IID: windows_core::GUID = <IWidgetUpdateRequestOptions as windows_core::Interface>::IID;
    const INSPECTABLE: bool = true;
}
impl windows_core::RuntimeName for WidgetUpdateRequestOptions {
    const NAME: &'static str = "Microsoft.Windows.Widgets.Providers.WidgetUpdateRequestOptions";
}
unsafe impl Send for WidgetUpdateRequestOptions {}
unsafe impl Sync for WidgetUpdateRequestOptions {}
