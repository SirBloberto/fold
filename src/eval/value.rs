use std::rc::Rc;

use crate::maths::path::Path;
use crate::maths::shape::{Bounds, Reach};
use crate::maths::{Rgba, Vec2};
use crate::syntax::ast::{Expr, Stmt};
use crate::tape::Scalar;

#[derive(Clone)]
pub enum Value<'a> {
    Num(Scalar),
    Vec2(Vec2),
    Rgba(Rgba),
    Func(Rc<Closure<'a>>),
    Shape(Rc<Shape<'a>>),
}

pub struct Closure<'a> {
    pub name: Option<&'a str>,
    pub params: Vec<&'a str>,
    pub body: Body<'a>,
    pub captured: Vec<(&'a str, Value<'a>)>,
}

pub enum Body<'a> {
    Block(&'a [Stmt]),
    Expr(&'a Expr),
}

pub struct Shape<'a> {
    pub kind: ShapeKind<'a>,
    // Unknown or unbounded shapes use the canvas only when an anchor is read.
    pub bounds: Option<Bounds>,
    pub reach: Reach,
}

#[derive(Clone)]
pub enum ShapeKind<'a> {
    Circle(Scalar),
    Rect(Vec2),
    Segment(Vec2, Vec2),
    Path(Rc<Path>),
    Custom(Rc<Closure<'a>>),
}

pub fn new_shape<'a>(
    kind: ShapeKind<'a>,
    bounds: impl Into<Option<Bounds>>,
    reach: Reach,
) -> Value<'a> {
    Value::Shape(Rc::new(Shape {
        kind,
        bounds: bounds.into(),
        reach,
    }))
}

impl Value<'_> {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Num(_) => "num",
            Value::Vec2(_) => "vec2",
            Value::Rgba(_) => "rgba",
            Value::Func(_) => "func",
            Value::Shape(_) => "shape",
        }
    }

    pub fn a_type(&self) -> String {
        let article = if matches!(self, Value::Rgba(_)) {
            "an"
        } else {
            "a"
        };
        format!("{article} {}", self.type_name())
    }
}
