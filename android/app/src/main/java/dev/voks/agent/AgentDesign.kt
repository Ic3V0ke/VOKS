package dev.voks.agent

import android.animation.ValueAnimator
import android.app.Activity
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.RenderEffect
import android.graphics.Shader
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsetsController
import android.view.accessibility.AccessibilityNodeInfo
import android.view.animation.PathInterpolator
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import kotlin.math.roundToInt

internal enum class RowTone { NEUTRAL, BLUE, GREEN, RED }

internal class AgentDesign(private val activity: Activity, private val prefs: AgentPreferences, selectTab: (Int) -> Unit) {
    val dark = when (prefs.theme) {
        AgentTheme.SYSTEM -> activity.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
        AgentTheme.DARK -> true
        AgentTheme.LIGHT -> false
    }
    val bg = color(0x101012, 0xF2F2F7)
    val surface = color(0x202023, 0xFFFFFF)
    val surface2 = color(0x29292E, 0xE8E8ED)
    val ink = color(0xF7F7FA, 0x151518)
    val muted = color(0xA0A0A9, 0x65656F)
    val sub = color(0x777780, 0x8C8C95)
    val blue = color(0x0A84FF, 0x007AFF)
    val good = color(0x32D75E, 0x248B42)
    val red = color(0xFF453A, 0xE23630)
    val line = if (dark) 0x13FFFFFF else 0x12000000
    val narrow = activity.resources.configuration.screenWidthDp <= 350
    private val pagePadding = if (narrow) 14 else 20
    private val root = FrameLayout(activity).apply { setBackgroundColor(bg) }
    private val viewport = object : FrameLayout(activity) {
        override fun onMeasure(width: Int, height: Int) {
            super.onMeasure(MeasureSpec.makeMeasureSpec(minOf(MeasureSpec.getSize(width), dp(480)), MeasureSpec.EXACTLY), height)
        }
    }
    private val scroll = ScrollView(activity).apply {
        isFillViewport = true
        isVerticalScrollBarEnabled = false
        id = View.generateViewId()
    }
    private val navigation = FloatingNavigation(activity, this, selectTab)
    private val navFade = FrameLayout(activity)
    private val spring = PathInterpolator(.2f, .82f, .22f, 1f)
    private var shade: View? = null
    private var panel: ScrollView? = null
    private var toast: View? = null
    private var focusBeforeSheet: View? = null

    @Suppress("DEPRECATION")
    fun mount() {
        activity.window.statusBarColor = bg
        activity.window.navigationBarColor = bg
        activity.window.isNavigationBarContrastEnforced = false
        viewport.background = GradientDrawable().apply {
            gradientType = GradientDrawable.RADIAL_GRADIENT
            colors = intArrayOf(if (dark) 0xFF151517.toInt() else 0xFFEDEDF2.toInt(), bg)
            gradientRadius = dp(380).toFloat()
            setGradientCenter(.5f, 0f)
        }
        viewport.addView(scroll, FrameLayout.LayoutParams(-1, -1))
        navFade.background = GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM, intArrayOf(alpha(bg, 0), bg, bg))
        navFade.setPadding(dp(20), dp(25), dp(20), dp(16))
        navFade.addView(navigation, FrameLayout.LayoutParams(-1, dp(64)))
        viewport.addView(navFade, FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM))
        root.addView(viewport, FrameLayout.LayoutParams(-1, -1, Gravity.CENTER))
        val mode = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
        root.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(view: View) {
                view.windowInsetsController?.setSystemBarsAppearance(if (dark) 0 else mode, mode)
                view.removeOnAttachStateChangeListener(this)
            }

            override fun onViewDetachedFromWindow(view: View) = Unit
        })
        activity.setContentView(root)
    }

    fun page(tab: Int, reset: Boolean, animate: Boolean, draw: LinearLayout.() -> Unit) {
        val offset = if (reset) 0 else scroll.scrollY
        val view = column().apply {
            setPadding(dp(pagePadding), dp(20), dp(pagePadding), dp(116))
            draw()
        }
        scroll.removeAllViews()
        scroll.addView(view, ViewGroup.LayoutParams(-1, -2))
        scroll.scrollTo(0, 0)
        if (offset > 0) scroll.post { if (view.parent === scroll) scroll.scrollTo(0, offset) }
        navigation.select(tab)
        if (animate && motion()) {
            view.alpha = .25f
            view.translationY = dp(8).toFloat()
            view.animate().alpha(1f).translationY(0f).setInterpolator(spring).setDuration(270).start()
        }
    }

    fun scrollPosition() = scroll.scrollY
    fun restoreScroll(offset: Int) { if (offset > 0) scroll.post { scroll.scrollTo(0, offset) } }

    fun sheet(title: String, onClose: () -> Unit, draw: LinearLayout.() -> Unit) {
        val entering = panel == null
        val body = column().apply {
            setPadding(dp(20), dp(10), dp(20), dp(25))
            val handle = View(activity).apply { background = shape(alpha(sub, 128), 20) }
            addView(handle, LinearLayout.LayoutParams(dp(36), dp(5)).apply { gravity = Gravity.CENTER_HORIZONTAL })
            add(horizontal().apply {
                addView(heading(title, 24), LinearLayout.LayoutParams(0, -2, 1f))
                addView(iconButton(R.drawable.voks_close, "Закрыть", small = true, action = onClose), LinearLayout.LayoutParams(dp(32), dp(32)))
            }, 16)
            val contents = column().apply(draw)
            add(contents, 14)
        }
        if (entering) {
            focusBeforeSheet = root.findFocus()
            viewport.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
            if (viewport.isHardwareAccelerated) {
                viewport.setRenderEffect(RenderEffect.createBlurEffect(dp(3).toFloat(), dp(3).toFloat(), Shader.TileMode.CLAMP))
            }
            shade = View(activity).apply {
                setBackgroundColor(0x77000000)
                setOnClickListener { onClose() }
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
                root.addView(this, FrameLayout.LayoutParams(-1, -1))
                if (motion()) {
                    alpha = 0f
                    animate().alpha(1f).setDuration(220).start()
                }
            }
            panel = object : ScrollView(activity) {
                override fun onMeasure(width: Int, height: Int) {
                    val available = root.height.takeIf { it > 0 } ?: activity.resources.displayMetrics.heightPixels
                    super.onMeasure(
                        MeasureSpec.makeMeasureSpec(minOf(MeasureSpec.getSize(width), dp(480)), MeasureSpec.EXACTLY),
                        MeasureSpec.makeMeasureSpec((available * .90f).roundToInt(), MeasureSpec.AT_MOST),
                    )
                }
            }.apply {
                background = GradientDrawable().apply {
                    setColor(surface)
                    cornerRadii = FloatArray(8) { if (it < 4) dp(32).toFloat() else 0f }
                }
                isVerticalScrollBarEnabled = false
                elevation = dp(18).toFloat()
                isClickable = true
                root.addView(this, FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL))
                if (motion()) {
                    translationY = activity.resources.displayMetrics.heightPixels.toFloat()
                    post {
                        translationY = height.toFloat()
                        animate().translationY(0f).setDuration(450).setInterpolator(PathInterpolator(.22f, .85f, .25f, 1f)).start()
                    }
                }
            }
        }
        panel?.apply {
            accessibilityPaneTitle = title
            val offset = scrollY
            removeAllViews()
            addView(body)
            if (offset > 0) post { if (body.parent === this) scrollTo(0, offset) }
        }
    }

    fun closeSheet() {
        shade?.let(root::removeView)
        panel?.let(root::removeView)
        shade = null
        panel = null
        viewport.setRenderEffect(null)
        viewport.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
        focusBeforeSheet?.requestFocus()
        focusBeforeSheet = null
    }

    fun announce(message: String) {
        toast?.let(root::removeView)
        val item = horizontal().apply {
            background = glass(100)
            elevation = dp(22).toFloat()
            setPadding(dp(17), dp(12), dp(17), dp(12))
            addView(icon(R.drawable.voks_check, good), LinearLayout.LayoutParams(dp(19), dp(19)))
            addView(text(message, 13).apply {
                maxWidth = (root.width - dp(100)).coerceAtLeast(dp(155))
            }, LinearLayout.LayoutParams(-2, -2).apply { marginStart = dp(9) })
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        }
        toast = item
        root.addView(item, FrameLayout.LayoutParams(-2, -2, Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL).apply { bottomMargin = dp(105) })
        if (motion()) {
            item.alpha = 0f
            item.translationY = dp(14).toFloat()
            item.scaleX = .93f
            item.scaleY = .93f
            item.animate().alpha(1f).translationY(0f).scaleX(1f).scaleY(1f).setInterpolator(spring).setDuration(350).start()
        }
        item.announceForAccessibility(message)
        item.postDelayed({ if (toast === item) { root.removeView(item); toast = null } }, 2700)
    }

    fun top(trailing: View): LinearLayout = horizontal().apply {
        val brand = horizontal()
        val logo = ImageView(activity).apply {
            setImageResource(R.drawable.voks_mark)
            scaleType = ImageView.ScaleType.FIT_CENTER
        }
        brand.addView(logo, LinearLayout.LayoutParams(dp(30), dp(30)))
        brand.addView(text("VOKS", 12, weight = 750, tracking = .20f), LinearLayout.LayoutParams(-2, -2).apply { marginStart = dp(8) })
        addView(brand, LinearLayout.LayoutParams(0, -2, 1f))
        addView(trailing, LinearLayout.LayoutParams(-2, -2))
    }

    fun headline(title: String, trailing: View? = null) = horizontal().apply {
        gravity = Gravity.BOTTOM
        val size = if (narrow) 32 else 36
        addView(text(title, size, weight = 730, tracking = -.046f).apply { isAccessibilityHeading = true },
            LinearLayout.LayoutParams(0, -2, 1f))
        trailing?.let { addView(it, LinearLayout.LayoutParams(-2, -2).apply { marginStart = dp(8) }) }
    }

    fun backTitle(title: String, back: () -> Unit) = horizontal().apply {
        addView(iconButton(R.drawable.voks_back, "Назад", size = 19, action = back))
        addView(heading(title, 29), LinearLayout.LayoutParams(-2, -2).apply { marginStart = dp(12) })
    }

    fun badge(label: String, ready: Boolean = true) = horizontal().apply {
        background = shape(surface, 30, line)
        setPadding(dp(10), dp(7), dp(10), dp(7))
        addView(FrameLayout(activity).apply {
            if (ready) background = shape(0x1830D158, 20)
            addView(View(activity).apply { background = shape(if (ready) good else red, 10) },
                FrameLayout.LayoutParams(dp(7), dp(7), Gravity.CENTER))
        }, LinearLayout.LayoutParams(dp(13), dp(13)))
        addView(text(label, 11, muted), LinearLayout.LayoutParams(-2, -2).apply { marginStart = dp(3) })
    }

    fun heading(value: String, size: Int = 22) = text(value, size, weight = 680, tracking = -.027f).apply { isAccessibilityHeading = true }
    fun hint(value: String) = text(value, 12, muted, lineHeight = 1.50f)
    fun paragraph(value: String, center: Boolean = false) = text(value, 14, muted, lineHeight = 1.45f).apply {
        if (center) gravity = Gravity.CENTER
    }
    fun foot(value: String) = text(value, 11, sub, lineHeight = 1.5f).apply { gravity = Gravity.CENTER }

    fun text(value: String, size: Int = 16, tint: Int = ink, weight: Int = 400, tracking: Float = 0f, lineHeight: Float = 1.2f) =
        TextView(activity).apply {
            text = value
            textSize = size.toFloat()
            setTextColor(tint)
            typeface = Typeface.create(Typeface.create("sans-serif", Typeface.NORMAL), weight, false)
            letterSpacing = tracking
            includeFontPadding = false
            setLineSpacing(0f, lineHeight)
        }

    fun icon(resource: Int, tint: Int) = ImageView(activity).apply {
        setImageResource(resource)
        setColorFilter(tint)
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }

    fun iconButton(resource: Int, description: String, small: Boolean = false, size: Int = if (small) 17 else 24, action: () -> Unit) =
        FrameLayout(activity).apply {
            val outer = dp(if (small) 32 else 42)
            layoutParams = LinearLayout.LayoutParams(outer, outer)
            minimumWidth = outer
            minimumHeight = outer
            background = ripple(if (small) shape(surface2, 30) else glass(30), 30)
            addView(icon(resource, ink), FrameLayout.LayoutParams(dp(size), dp(size), Gravity.CENTER))
            contentDescription = description
            accessibleButton()
            pressScale(this)
            setOnClickListener { action() }
        }

    fun button(value: String, resource: Int? = null, primary: Boolean = true, danger: Boolean = false,
               enabled: Boolean = true, spinning: Boolean = false, action: () -> Unit) = horizontal().apply {
        val color = if (primary) Color.WHITE else blue
        val fill = when { danger -> red; primary -> blue; else -> surface }
        gravity = Gravity.CENTER
        minimumHeight = dp(if (primary) 51 else 49)
        setPadding(dp(14), dp(7), dp(14), dp(7))
        background = ripple(shape(fill, 17, if (primary) 0x25FFFFFF else line), 17)
        resource?.let {
            val image = icon(it, color)
            addView(image, LinearLayout.LayoutParams(dp(20), dp(20)).apply { marginEnd = dp(9) })
            if (spinning) rotateWhileAttached(image)
        }
        addView(text(value, 16, color, weight = 650).apply { gravity = Gravity.CENTER })
        contentDescription = value
        accessibleButton()
        pressScale(this)
        setOnClickListener { action() }
        isEnabled = enabled
        alpha = if (enabled || spinning) 1f else .4f
    }

    fun group(inSheet: Boolean = false, draw: LinearLayout.() -> Unit) = column().apply {
        background = shape(if (inSheet) bg else surface, 20, line)
        clipToOutline = true
        draw()
    }

    fun LinearLayout.section(title: String, description: String? = null, draw: LinearLayout.() -> Unit) {
        add(text(title, 13, muted, weight = 550, tracking = .006f).apply {
            isAccessibilityHeading = true
            setPadding(dp(3), 0, dp(3), 0)
        }, 12)
        add(group(draw = draw), 10)
        description?.let { add(hint(it).apply { setPadding(dp(5), 0, dp(5), 0) }, 9) }
    }

    fun LinearLayout.item(resource: Int?, label: String, description: String? = null,
                          value: String? = null, ok: Boolean = false, tone: RowTone = RowTone.NEUTRAL,
                          checked: Boolean? = null, selected: Boolean = false, action: (() -> Unit)? = null,
                          change: ((Boolean) -> Unit)? = null) {
        if (childCount > 0) addView(View(activity).apply { setBackgroundColor(line) },
            LinearLayout.LayoutParams(-1, dp(1)).apply { marginStart = dp(if (resource == null) 14 else 59) })
        val toggle = checked?.let { LiquidToggle(activity, this@AgentDesign, it) }
        val physicalClick: (() -> Unit)? = if (change == null) action else {
            { toggle?.let { val next = !it.on; change(next); it.update(next) } }
        }
        addView(horizontal().apply {
            minimumHeight = dp(if (resource == null) 50 else 57)
            val padding = dp(if (narrow) 11 else 14)
            val spacing = dp(if (narrow) 9 else 12)
            setPadding(padding, dp(10), padding, dp(10))
            resource?.let {
                val color = when (tone) { RowTone.BLUE -> blue; RowTone.GREEN -> good; RowTone.RED -> red; RowTone.NEUTRAL -> ink }
                val fill = when (tone) {
                    RowTone.BLUE -> 0x180A84FF
                    RowTone.GREEN -> 0x1832D75E
                    RowTone.RED -> 0x18FF453A
                    RowTone.NEUTRAL -> surface2
                }
                val tile = FrameLayout(activity).apply {
                    background = shape(fill, 10)
                    addView(icon(it, color), FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER))
                }
                addView(tile, LinearLayout.LayoutParams(dp(34), dp(34)).apply { marginEnd = spacing })
            }
            val words = column().apply {
                add(text(label, 16, weight = 500, tracking = -.0125f), 0)
                description?.let { add(text(it, 12, muted, lineHeight = 1.3f), 4) }
            }
            addView(words, LinearLayout.LayoutParams(0, -2, 1f))
            value?.let {
                addView(text(it, if (narrow) 12 else 13, if (ok) good else muted).apply {
                    gravity = Gravity.END
                    maxWidth = dp(minOf(activity.resources.configuration.screenWidthDp - pagePadding * 2, 440) * 45 / 100)
                    isSingleLine = true
                    ellipsize = TextUtils.TruncateAt.END
                }, LinearLayout.LayoutParams(-2, -2).apply { marginStart = spacing })
            }
            when {
                toggle != null -> addView(toggle, LinearLayout.LayoutParams(dp(49), dp(29)).apply { marginStart = spacing })
                selected -> addView(icon(R.drawable.voks_check, blue), LinearLayout.LayoutParams(dp(19), dp(19)).apply { marginStart = spacing })
                physicalClick != null && resource != null -> addView(icon(R.drawable.voks_chev, sub),
                    LinearLayout.LayoutParams(dp(15), dp(15)).apply { marginStart = spacing })
            }
            if (physicalClick != null) {
                background = ripple(null, 0)
                contentDescription = listOfNotNull(label, description, value).joinToString(", ")
                accessibleButton(toggle)
                if (resource == null) isSelected = selected
                setOnClickListener { physicalClick() }
            }
        }, LinearLayout.LayoutParams(-1, -2))
    }

    fun deviceTile(resource: Int, size: Int, iconSize: Int, status: Boolean? = null, phone: Boolean = false) =
        FrameLayout(activity).apply {
            clipChildren = false
            clipToPadding = false
            val compact = status == null
            background = gradient(if (compact) 19 else 25,
                if (dark) intArrayOf(0xFF303033.toInt(), 0xFF232326.toInt()) else intArrayOf(Color.WHITE, 0xFFF0F0F4.toInt()), line)
            if (!compact) elevation = dp(4).toFloat()
            layoutParams = FrameLayout.LayoutParams(dp(size), dp(size), Gravity.CENTER)
            addView(icon(resource, ink), FrameLayout.LayoutParams(dp(iconSize), dp(if (phone) 43 else iconSize), Gravity.CENTER))
            status?.let { ready ->
                val badge = FrameLayout(activity).apply {
                    background = shape(if (ready) 0xFF32D75E.toInt() else surface2, 25, bg, borderWidth = 3)
                    addView(icon(if (ready) R.drawable.voks_check_diagram else R.drawable.voks_alert_diagram,
                        if (ready) 0xFF092B11.toInt() else muted), FrameLayout.LayoutParams(dp(13), dp(13), Gravity.CENTER))
                }
                addView(badge, FrameLayout.LayoutParams(dp(25), dp(25), Gravity.BOTTOM or Gravity.RIGHT).apply {
                    rightMargin = -dp(5)
                    bottomMargin = -dp(6)
                })
            }
        }

    fun stepMark(resource: Int, success: Boolean = false) = FrameLayout(activity).apply {
        background = shape(if (success) 0x2030D158 else 0x1A0A84FF, 23)
        layoutParams = LinearLayout.LayoutParams(dp(68), dp(68)).apply { gravity = Gravity.CENTER_HORIZONTAL }
        addView(icon(resource, if (success) good else blue), FrameLayout.LayoutParams(dp(36), dp(36), Gravity.CENTER))
    }

    fun column() = LinearLayout(activity).apply { orientation = LinearLayout.VERTICAL }
    fun horizontal() = LinearLayout(activity).apply { orientation = LinearLayout.HORIZONTAL; gravity = Gravity.CENTER_VERTICAL }
    fun LinearLayout.add(view: View, gap: Int = 0, width: Int = -1, height: Int = -2, align: Int = Gravity.NO_GRAVITY) {
        val params = (view.layoutParams as? LinearLayout.LayoutParams) ?: LinearLayout.LayoutParams(
            if (width > 0) dp(width) else width, if (height > 0) dp(height) else height,
        )
        params.topMargin = dp(gap)
        if (align != Gravity.NO_GRAVITY) params.gravity = align
        addView(view, params)
    }

    fun space(height: Int) = View(activity).apply { layoutParams = LinearLayout.LayoutParams(-1, dp(height)) }
    fun motion() = !prefs.reduceMotion && ValueAnimator.areAnimatorsEnabled()
    fun dp(value: Int) = (value * activity.resources.displayMetrics.density).roundToInt()
    fun alpha(color: Int, alpha: Int) = (color and 0xFFFFFF) or (alpha shl 24)

    fun shape(fill: Int, radius: Int, outline: Int? = null, borderWidth: Int = 1) = GradientDrawable().apply {
        setColor(fill)
        cornerRadius = dp(radius).toFloat()
        outline?.let { setStroke(dp(borderWidth), it) }
    }

    fun gradient(radius: Int, colors: IntArray, outline: Int? = null) =
        GradientDrawable(GradientDrawable.Orientation.TL_BR, colors).apply {
            cornerRadius = dp(radius).toFloat()
            outline?.let { setStroke(dp(1), it) }
        }

    fun glass(radius: Int) = if (dark) gradient(radius, intArrayOf(0xD234343A.toInt(), 0xC3242429.toInt()), 0x28FFFFFF)
        else gradient(radius, intArrayOf(0xE8FFFFFF.toInt(), 0xBAFFFFFF.toInt()), 0xEDFFFFFF.toInt())

    private fun color(night: Int, day: Int) = 0xFF000000.toInt() or (if (dark) night else day)
    private fun ripple(content: GradientDrawable?, radius: Int) =
        RippleDrawable(ColorStateList.valueOf(if (dark) 0x24FFFFFF else 0x16000000), content, shape(Color.WHITE, radius))

    private fun View.accessibleButton(toggle: LiquidToggle? = null) {
        isFocusable = true
        accessibilityDelegate = object : View.AccessibilityDelegate() {
            override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
                super.onInitializeAccessibilityNodeInfo(host, info)
                info.className = if (toggle == null) "android.widget.Button" else "android.widget.Switch"
                if (toggle != null) {
                    info.isCheckable = true
                    info.isChecked = toggle.on
                }
            }
        }
    }

    fun pressScale(view: View, scale: Float = .97f) {
        view.setOnTouchListener { _, event ->
            if (motion()) when (event.actionMasked) {
                android.view.MotionEvent.ACTION_DOWN -> view.animate().scaleX(scale).scaleY(scale).setDuration(100).start()
                android.view.MotionEvent.ACTION_UP, android.view.MotionEvent.ACTION_CANCEL ->
                    view.animate().scaleX(1f).scaleY(1f).setDuration(225).setInterpolator(spring).start()
            }
            false
        }
    }

    private fun rotateWhileAttached(view: View) {
        if (!motion()) return
        val spin = android.animation.ObjectAnimator.ofFloat(view, View.ROTATION, 0f, 360f).apply {
            duration = 1000
            repeatCount = ValueAnimator.INFINITE
            interpolator = android.view.animation.LinearInterpolator()
        }
        view.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: View) { spin.start() }
            override fun onViewDetachedFromWindow(v: View) { spin.cancel() }
        })
    }
}
