use crate::desktop_session::{self, DesktopRequest};
use axum::{
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

#[derive(Clone, Copy)]
pub(crate) struct Listener(pub(crate) Option<u16>);

pub(crate) const INTERNAL_SCHEME: &str = "GatewayDesktopCookie ";
const DESKTOP_SCHEME: &str = "DesktopSession ";

pub(crate) fn scope<'a>(
    listener: Listener,
    method: &str,
    headers: &'a HeaderMap,
) -> Option<DesktopRequest<'a>> {
    desktop_session::for_request(
        "gateway",
        listener.0?,
        method,
        headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_bytes())),
    )
}

pub(crate) fn cookie(response: &mut Response, value: String) {
    let mut value = HeaderValue::from_str(&value).expect("Platform cookie is a valid header");
    value.set_sensitive(true);
    response.headers_mut().insert(header::SET_COOKIE, value);
}

fn ended() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [("x-soulsteads-desktop-session", "ended")],
    )
        .into_response()
}

pub(crate) async fn authenticate(
    State(listener): State<Listener>,
    mut request: Request,
    next: Next,
) -> Response {
    let authorization = request.headers().get(header::AUTHORIZATION);
    if authorization.is_some_and(|value| value.as_bytes().starts_with(INTERNAL_SCHEME.as_bytes())) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if let Some(binding) = authorization
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix(DESKTOP_SCHEME))
    {
        if request
            .headers()
            .get_all(header::AUTHORIZATION)
            .iter()
            .count()
            != 1
            || !request.uri().path().starts_with("/v1/")
        {
            return ended();
        }
        let Some(token) = scope(listener, request.method().as_str(), request.headers())
            .and_then(|scope| scope.bound(binding))
        else {
            return ended();
        };
        let mut authorization = HeaderValue::from_str(&format!("{INTERNAL_SCHEME}{token}"))
            .expect("Platform session token is a valid header");
        authorization.set_sensitive(true);
        request
            .headers_mut()
            .insert(header::AUTHORIZATION, authorization);
    }
    next.run(request).await
}
