package dev.voks.agent

import android.animation.ArgbEvaluator
import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import android.view.Gravity
import android.view.View
import android.view.accessibility.AccessibilityNodeInfo
import android.view.animation.LinearInterpolator
import android.view.animation.PathInterpolator
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView

internal class FloatingNavigation(context: Context, private val design: AgentDesign, activate: (Int) -> Unit) : FrameLayout(context) {
    private val marker = View(context).apply {
        background = if (design.dark) design.gradient(99, intArrayOf(0x22FFFFFF, 0x08FFFFFF), 0x21FFFFFF)
            else design.shape(0x17787880, 99)
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
    }
    private val icons = mutableListOf<ImageView>()
    private val labels = mutableListOf<TextView>()
    private val tabs = design.horizontal()
    private var selected = -1
    private var position = 0f
    private var glide: ValueAnimator? = null

    init {
        setPadding(design.dp(4), design.dp(4), design.dp(4), design.dp(4))
        background = design.glass(99)
        elevation = design.dp(6).toFloat()
        addView(marker, LayoutParams(0, -1))
        addView(tabs, LayoutParams(-1, -1))
        listOf(R.drawable.voks_home to "Главная", R.drawable.voks_monitor to "Устройства", R.drawable.voks_gear to "Настройки")
            .forEachIndexed { index, (image, name) ->
                val icon = design.icon(image, design.muted).also(icons::add)
                val caption = design.text(name, 10, design.muted, 500).also(labels::add)
                val button = design.column().apply {
                    gravity = Gravity.CENTER
                    contentDescription = name
                    addView(icon, LinearLayout.LayoutParams(design.dp(23), design.dp(23)))
                    addView(caption, LinearLayout.LayoutParams(-2, -2).apply { topMargin = design.dp(4) })
                    isFocusable = true
                    accessibilityDelegate = object : AccessibilityDelegate() {
                        override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
                            super.onInitializeAccessibilityNodeInfo(host, info)
                            info.className = "android.widget.Button"
                        }
                    }
                    setOnClickListener { activate(index) }
                    design.pressScale(this, .96f)
                }
                tabs.addView(button, LinearLayout.LayoutParams(0, -1, 1f))
            }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val width = (MeasureSpec.getSize(widthMeasureSpec) - paddingLeft - paddingRight).coerceAtLeast(0)
        marker.layoutParams.width = width / 3
        super.onMeasure(widthMeasureSpec, heightMeasureSpec)
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        marker.translationX = tabWidth() * position
    }

    private fun tabWidth() = (width - paddingLeft - paddingRight) / 3f

    fun select(index: Int) {
        if (selected == index) return
        val animate = selected >= 0 && width > 0 && design.motion()
        selected = index
        for (i in icons.indices) {
            val active = i == index
            val color = if (active) design.blue else design.muted
            icons[i].setColorFilter(color)
            labels[i].setTextColor(color)
            labels[i].typeface = android.graphics.Typeface.create(labels[i].typeface, if (active) 650 else 500, false)
            tabs.getChildAt(i).isSelected = active
        }
        glide?.cancel()
        if (animate) {
            glide = ValueAnimator.ofFloat(position, index.toFloat()).apply {
                duration = 520
                interpolator = PathInterpolator(.2f, 1.12f, .28f, 1f)
                addUpdateListener { move(it.animatedValue as Float) }
                start()
            }
        } else move(index.toFloat())
    }

    private fun move(index: Float) {
        position = index
        marker.translationX = tabWidth() * position
    }

    override fun onDetachedFromWindow() {
        glide?.cancel()
        super.onDetachedFromWindow()
    }
}

internal class LiquidToggle(context: Context, private val design: AgentDesign, start: Boolean) : View(context) {
    var on = start
        private set
    private var position = if (start) 1f else 0f
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val colors = ArgbEvaluator()
    private var slide: ValueAnimator? = null

    init { importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO }

    fun update(next: Boolean) {
        on = next
        val end = if (next) 1f else 0f
        slide?.cancel()
        if (design.motion()) {
            slide = ValueAnimator.ofFloat(position, end).apply {
                duration = 420
                interpolator = PathInterpolator(.2f, 1.3f, .3f, 1f)
                addUpdateListener { position = it.animatedValue as Float; invalidate() }
                start()
            }
        } else {
            position = end
            invalidate()
        }
        parent?.notifySubtreeAccessibilityStateChanged(this, this, android.view.accessibility.AccessibilityEvent.CONTENT_CHANGE_TYPE_UNDEFINED)
    }

    override fun onDraw(canvas: Canvas) {
        val radius = height / 2f
        val border = design.dp(2)
        val thumbRadius = (height - border * 2) / 2f
        val blending = position.coerceIn(0f, 1f)
        paint.color = colors.evaluate(blending, 0x55787880, 0xFF30D158.toInt()) as Int
        canvas.drawRoundRect(0f, 0f, width.toFloat(), height.toFloat(), radius, radius, paint)
        val center = radius + (width - height) * position.coerceIn(-.035f, 1.035f)
        paint.color = 0x14000000
        canvas.drawCircle(center, radius + design.dp(1), thumbRadius + .7f, paint)
        paint.color = Color.WHITE
        canvas.drawCircle(center, radius, thumbRadius, paint)
    }

    override fun onDetachedFromWindow() {
        slide?.cancel()
        super.onDetachedFromWindow()
    }
}

internal fun AgentDesign.connectionDiagram(context: Context, ready: Boolean, computerConnected: Boolean): View =
    horizontal().apply {
        clipChildren = false
        val side = if (narrow) 76 else 88
        fun tile(resource: Int, on: Boolean, phone: Boolean) = FrameLayout(context).apply {
            clipChildren = false
            addView(deviceTile(resource, side, if (phone) 38 else 42, on, phone))
        }
        addView(tile(R.drawable.voks_mobile_diagram, ready, true), LinearLayout.LayoutParams(0, -1, 1f))
        addView(FrameLayout(context).apply {
            addView(ConnectionPulse(context, this@connectionDiagram, ready), FrameLayout.LayoutParams(-1, -1))
            addView(FrameLayout(context).apply {
                background = shape(bg, 35, line)
                addView(icon(if (ready) R.drawable.voks_lock else R.drawable.voks_link, if (ready) good else muted),
                    FrameLayout.LayoutParams(dp(16), dp(16), Gravity.CENTER))
            }, FrameLayout.LayoutParams(dp(35), dp(35), Gravity.CENTER))
        }, LinearLayout.LayoutParams(0, -1, 1.15f))
        addView(tile(R.drawable.voks_monitor_diagram, computerConnected, false), LinearLayout.LayoutParams(0, -1, 1f))
    }

private class ConnectionPulse(context: Context, private val design: AgentDesign, private val connected: Boolean) : View(context) {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val ease = PathInterpolator(.42f, 0f, .58f, 1f)
    private var rail: Shader? = null
    private val signalWidth = design.dp(17).toFloat()
    private val signal = LinearGradient(0f, 0f, signalWidth, 0f, intArrayOf(0, design.good, 0), null, Shader.TileMode.CLAMP)
    private var time = 0f
    private val pulse = ValueAnimator.ofFloat(0f, 1f).apply {
        duration = 3000
        repeatCount = ValueAnimator.INFINITE
        interpolator = LinearInterpolator()
        addUpdateListener { time = it.animatedValue as Float; invalidate() }
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        if (connected && w > 0) rail = LinearGradient(0f, 0f, w.toFloat(), 0f,
            intArrayOf(0, 0x6532D75E, 0x6532D75E, 0), null, Shader.TileMode.CLAMP)
    }

    override fun onVisibilityAggregated(visible: Boolean) {
        super.onVisibilityAggregated(visible)
        if (visible && connected && design.motion()) {
            if (!pulse.isStarted) pulse.start()
        } else pulse.cancel()
    }

    override fun onDetachedFromWindow() {
        pulse.cancel()
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val y = height / 2f
        val line = design.dp(1).toFloat()
        paint.color = if (connected) Color.WHITE else design.line
        paint.shader = rail
        canvas.drawRect(0f, y - line, width.toFloat(), y + line, paint)
        if (!pulse.isRunning || time <= .20f || time >= .90f) return
        val x = width * .85f * ease.getInterpolation(((time - .20f) / .55f).coerceIn(0f, 1f))
        val visibility = when {
            time < .35f -> ease.getInterpolation((time - .20f) / .15f)
            time > .75f -> ease.getInterpolation((.90f - time) / .15f)
            else -> 1f
        }
        canvas.save()
        canvas.translate(x, 0f)
        paint.shader = signal
        paint.alpha = (visibility * 255).toInt()
        canvas.drawRoundRect(0f, y - design.dp(2), signalWidth, y + design.dp(2), line, line, paint)
        canvas.restore()
    }
}

internal class SetupProgress(context: Context, private val design: AgentDesign, from: Int, step: Int) : View(context) {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private var fraction = step / 5f
    private val animator = if (from != step && design.motion()) ValueAnimator.ofFloat(from / 5f, fraction).apply {
        duration = 400
        interpolator = PathInterpolator(.25f, .1f, .25f, 1f)
        addUpdateListener { fraction = it.animatedValue as Float; invalidate() }
    } else null

    override fun onAttachedToWindow() { super.onAttachedToWindow(); animator?.start() }
    override fun onDetachedFromWindow() { animator?.cancel(); super.onDetachedFromWindow() }

    override fun onDraw(canvas: Canvas) {
        val radius = height / 2f
        paint.color = design.line
        canvas.drawRoundRect(0f, 0f, width.toFloat(), height.toFloat(), radius, radius, paint)
        paint.color = design.blue
        canvas.drawRoundRect(0f, 0f, width * fraction, height.toFloat(), radius, radius, paint)
    }
}
