package dev.voks.agent

import android.animation.ValueAnimator
import android.app.Activity
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.Switch
import android.widget.TextView

internal class AgentUi(private val activity: Activity, private val prefs: AgentPreferences) {
    val dark = when (prefs.theme) {
        AgentTheme.DARK -> true
        AgentTheme.LIGHT -> false
        AgentTheme.SYSTEM -> activity.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
    }
    private val canvasColor = color("#09090B", "#F2F2F7")
    private val surface = color("#1C1C1F", "#FFFFFF")
    private val stroke = color("#313136", "#DEDEE4")
    private val inkColor = color("#F6F6F8", "#16161A")
    private val secondary = color("#ABABB5", "#585861")
    private val accent = color("#82B8FF", "#0059AF")
    val good = color("#57D982", "#0C7536")
    val warning = color("#FFCA76", "#875000")

    fun applyTheme() {
        activity.setTheme(if (dark) android.R.style.Theme_Material_NoActionBar else android.R.style.Theme_Material_Light_NoActionBar)
    }

    @Suppress("DEPRECATION")
    fun page(scrollY: Int = 0, animate: Boolean = false, draw: LinearLayout.() -> Unit): ScrollView {
        activity.window.statusBarColor = canvasColor
        activity.window.navigationBarColor = canvasColor
        activity.window.decorView.systemUiVisibility = if (dark) 0 else View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
        val content = column().apply {
            setPadding(dp(20), dp(18), dp(20), dp(28))
            draw()
        }
        return ScrollView(activity).apply {
            isFillViewport = true
            setBackgroundColor(canvasColor)
            addView(content)
            activity.setContentView(this)
            if (scrollY != 0) post { scrollTo(0, scrollY) }
            if (animate && !prefs.reduceMotion && ValueAnimator.areAnimatorsEnabled()) {
                content.alpha = 0f
                content.translationY = dp(6).toFloat()
                content.animate().alpha(1f).translationY(0f).setDuration(170).start()
            }
        }
    }

    fun title(text: String) = text(text, 32, bold = true).apply { isAccessibilityHeading = true }
    fun subtitle(text: String) = text(text, 14, muted = true)
    fun heading(text: String) = text(text, 18, bold = true).apply { isAccessibilityHeading = true }

    fun text(value: String, size: Int = 16, muted: Boolean = false, bold: Boolean = false, tint: Int? = null) = TextView(activity).apply {
        text = value
        textSize = size.toFloat()
        setTextColor(tint ?: if (muted) secondary else inkColor)
        if (bold) typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        setLineSpacing(dp(2).toFloat(), 1f)
    }

    fun card(draw: LinearLayout.() -> Unit) = column().apply {
        background = shape(surface, 24, stroke)
        setPadding(dp(16), dp(15), dp(16), dp(15))
        draw()
    }

    fun button(label: String, primary: Boolean = false, enabled: Boolean = true, action: () -> Unit) = Button(activity).apply {
        text = label
        isAllCaps = false
        isEnabled = enabled
        gravity = Gravity.CENTER
        minimumHeight = dp(48)
        setPadding(dp(13), dp(7), dp(13), dp(7))
        setTextColor(if (primary) color("#101014", "#FFFFFF") else inkColor)
        alpha = if (enabled) 1f else .52f
        background = RippleDrawable(ColorStateList.valueOf(if (dark) 0x33FFFFFF else 0x27000000),
            shape(if (primary) color("#ECECF2", "#242429") else surface, 15, if (primary) null else stroke), null)
        setOnClickListener { action() }
    }

    fun toggle(label: String, value: Boolean, change: (Boolean) -> Unit) = Switch(activity).apply {
        text = label
        isChecked = value
        minimumHeight = dp(48)
        setTextColor(inkColor)
        setPadding(dp(3), 0, dp(3), 0)
        thumbTintList = ColorStateList(arrayOf(intArrayOf(android.R.attr.state_checked), intArrayOf()), intArrayOf(accent, secondary))
        setOnCheckedChangeListener { _, checked -> change(checked) }
    }

    fun LinearLayout.add(view: View, gap: Int = 10) {
        addView(view, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT)
            .apply { topMargin = dp(gap) })
    }

    private fun column() = LinearLayout(activity).apply { orientation = LinearLayout.VERTICAL }
    private fun dp(value: Int) = (value * activity.resources.displayMetrics.density + .5f).toInt()
    private fun color(night: String, day: String) = Color.parseColor(if (dark) night else day)
    private fun shape(fill: Int, radius: Int, outline: Int?) = GradientDrawable().apply {
        setColor(fill)
        cornerRadius = dp(radius).toFloat()
        outline?.let { setStroke(dp(1), it) }
    }
}
